// The whiteboard itself, shared by the native example (`whiteboard.rs`) and
// the browser build (`crates/threers-whiteboard-web`): no window, clock or
// file system in here, so it runs as it is in wasm. The host feeds it
// [`Input`], sets `now`, draws it with `App::draw` and writes or downloads
// what lands in `outbox`.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use threers::math::Rng;
use threers::overlay::Overlay;
use threers::prelude::*;
use threers::ui::input::TouchPhase;
use threers::ui::text_shortcuts::with_clipboard;
use threers::ui::text_touch::{EditAction, Request, TouchConfig, TouchSelection};
use threers::ui::{FieldKey, KeyModifiers, Rect as UiRect, TextField};
use threers::utils::png::encode_png;

const PAPER: u32 = 0xfbfbf8;
const ACCENT: u32 = 0x2b7de9;
const INK: u32 = 0x1e1e1e;
const STROKES: [u32; 10] = [
    INK, 0xe03131, 0x2f9e44, 0x1971c2, 0xf08c00, 0x868e96, 0xc2255c, 0x6741d9, 0x0c8599, 0x846358,
];
const BACKGROUNDS: [Option<u32>; 10] = [
    None,
    Some(0xffc9c9),
    Some(0xb2f2bb),
    Some(0xa5d8ff),
    Some(0xffec99),
    Some(0xe9ecef),
    Some(0xfcc2d7),
    Some(0xd0bfff),
    Some(0x99e9f2),
    Some(0xffd8a8),
];
const FILLS: [Fill; 6] = [Fill::Hachure, Fill::CrossHatch, Fill::Solid, Fill::Dots, Fill::Zigzag, Fill::Dashed];
const WIDTHS: [f32; 3] = [1.0, 2.0, 4.0];
const FONT_SIZES: [f32; 4] = [16.0, 20.0, 28.0, 36.0];
const FAMILIES: [Family; 4] = [Family::Sans, Family::Serif, Family::Mono, Family::Hand];
/// Katagami's five (Kevin Liu's open-licence family, set for 234 languages).
const KATAGAMI: [Family; 5] =
    [Family::KatagamiSans, Family::KatagamiRound, Family::KatagamiText, Family::KatagamiSerif, Family::KatagamiMono];
const ALIGNS: [Align; 3] = [Align::Left, Align::Center, Align::Right];
const TEXT_FLAGS: [TextFlag; 3] = [TextFlag::Bold, TextFlag::Italic, TextFlag::Underline];
const HEADS: [Heads; 6] = [Heads::Arrow, Heads::Triangle, Heads::Dot, Heads::Bar, Heads::Both, Heads::None];
const ROUGHNESS: [f32; 3] = [0.0, 1.0, 2.0];
/// Line height as a multiple of the type size.
const LINE: f32 = 1.25;
/// The grid's spacing, in board units.
const GRID: f32 = 20.0;
/// The angles turns and lines snap to.
const ANGLE_STEP: f32 = 15.0;

/// `angle` (radians) snapped to the angle step: always (`always`), else only
/// within 4° of one (a magnet).
fn snap_angle(angle: f32, always: bool) -> f32 {
    let step = ANGLE_STEP.to_radians();
    let snapped = (angle / step).round() * step;
    if always || (angle - snapped).abs() < 4f32.to_radians() { snapped } else { angle }
}

/// How far an attached arrow stops short of the outline, in board units.
const GAP: f32 = 6.0;
/// The keyword of the PNG chunk an export keeps its board in.
const PNG_KEY: &str = "threers-board";
/// Element canvases larger than this on a side are painted straight onto the
/// overlay each frame instead (zoomed far in, a cache would be all memory).
const MAX_RASTER: u32 = 3000;
/// Below this many points wide or high, the toolbar goes to the bottom and
/// the style panel only opens on request: the layout for phones.
const COMPACT_WIDTH: f32 = 760.0;
// (the style panel's height with an arrow's rows, and the read-outs below it)
const COMPACT_HEIGHT: f32 = 660.0;
/// Where a line of text's baseline sits below its top, as a multiple of the
/// type size, as the overlay lays it out (for the SVG and PDF exports).
const BASELINE: f32 = 0.95;

/// The keyboard's modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mods {
    shift: bool,
    control: bool,
    alt: bool,
    /// ⌘ on a Mac.
    meta: bool,
}

/// Input as the board takes it, from a window or a page. Positions are
/// overlay pixels from the top-left.
#[derive(Clone, Debug, PartialEq)]
enum Input {
    Press { x: f32, y: f32, clicks: u32, mods: Mods },
    Move { x: f32, y: f32 },
    Release { x: f32, y: f32 },
    /// A key by its DOM name (`"Backspace"`, `"a"`), with the text it types.
    Key { key: String, text: Option<String>, mods: Mods },
    /// Pixels to scroll, positive `dy` down the board.
    Wheel { dx: f32, dy: f32 },
    /// Zoom by `scale` about `(x, y)`.
    Pinch { scale: f32, x: f32, y: f32 },
    /// The gesture under way is called off (a second finger came down, to
    /// pan or pinch): the board goes back to how the last one left it.
    // A page's; a window has no fingers.
    #[allow(dead_code)]
    Cancel,
}

/// Which of the board [`App::draw_board`] draws, for a host that moves
/// what is being dragged on a layer of its own.
// A page's layers; a window draws everything.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pass {
    /// Everything.
    All,
    /// All but what is lifted or live: the board under a drag.
    Base,
    /// What is being dragged, with its selection: moved as a picture.
    Lifted,
    /// What changes shape as it follows (arrows attached to what moves).
    Live,
}

/// The pointer's shape over the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer {
    Default,
    Text,
    Hand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
    /// A picture: a PNG or a JPEG, kept as its file.
    Image,
}

impl Kind {
    const ALL: [Kind; 8] = [
        Kind::Rectangle,
        Kind::Diamond,
        Kind::Ellipse,
        Kind::Arrow,
        Kind::Line,
        Kind::Freedraw,
        Kind::Text,
        Kind::Image,
    ];

    fn name(self) -> &'static str {
        match self {
            Kind::Rectangle => "rectangle",
            Kind::Diamond => "diamond",
            Kind::Ellipse => "ellipse",
            Kind::Arrow => "arrow",
            Kind::Line => "line",
            Kind::Freedraw => "freedraw",
            Kind::Text => "text",
            Kind::Image => "image",
        }
    }

    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s)
    }

    /// Sized by a box: the shapes that hold a label and take an arrow.
    fn is_box(self) -> bool {
        matches!(self, Kind::Rectangle | Kind::Diamond | Kind::Ellipse)
    }

    /// Made of points.
    fn is_path(self) -> bool {
        matches!(self, Kind::Arrow | Kind::Line | Kind::Freedraw)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fill {
    Hachure,
    CrossHatch,
    Solid,
    Dots,
    Zigzag,
    Dashed,
}

impl Fill {
    fn name(self) -> &'static str {
        match self {
            Fill::Hachure => "hachure",
            Fill::CrossHatch => "cross-hatch",
            Fill::Solid => "solid",
            Fill::Dots => "dots",
            Fill::Zigzag => "zigzag",
            Fill::Dashed => "dashed",
        }
    }

    fn parse(s: &str) -> Option<Fill> {
        FILLS.into_iter().find(|f| f.name() == s)
    }
}

/// Where a text's lines sit in its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        }
    }

    /// How far across its box a line is moved, of the room it leaves.
    fn share(self) -> f32 {
        match self {
            Align::Left => 0.0,
            Align::Center => 0.5,
            Align::Right => 1.0,
        }
    }
}

/// A text's typeface. Sans is the board's own; the others are the host's
/// to give (a window, the system's fonts; a page, fonts it fetches), and
/// drawn in sans until it has. `Custom` is a font someone uploaded, by its
/// place in this thread's list of their names ([`custom_family`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Family {
    Sans,
    Serif,
    Mono,
    Hand,
    KatagamiSans,
    KatagamiRound,
    KatagamiText,
    KatagamiSerif,
    KatagamiMono,
    Custom(u16),
}

thread_local! {
    /// The names of the fonts uploaded, or met in a board, so far.
    static CUSTOM_FONTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The family of the font named `name`, the same each time it is asked for.
/// A name keeps letters, digits, spaces, `-` and `_` (it goes in a board
/// file's comma-separated column).
fn custom_family(name: &str) -> Family {
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let name = name.trim().to_string();
    CUSTOM_FONTS.with(|fonts| {
        let mut fonts = fonts.borrow_mut();
        let i = fonts.iter().position(|f| *f == name).unwrap_or_else(|| {
            fonts.push(name);
            fonts.len() - 1
        });
        Family::Custom(i as u16)
    })
}

impl Family {
    /// As a board file and a page name it: `serif`, or `font:Name`.
    fn name(self) -> String {
        match self {
            Family::Sans => "sans".into(),
            Family::Serif => "serif".into(),
            Family::Mono => "mono".into(),
            Family::Hand => "hand".into(),
            Family::KatagamiSans => "katagami-sans".into(),
            Family::KatagamiRound => "katagami-round".into(),
            Family::KatagamiText => "katagami-text".into(),
            Family::KatagamiSerif => "katagami-serif".into(),
            Family::KatagamiMono => "katagami-mono".into(),
            Family::Custom(_) => format!("font:{}", self.label()),
        }
    }

    /// What it is called: an uploaded font's own name.
    fn label(self) -> String {
        match self {
            Family::Custom(i) => CUSTOM_FONTS.with(|f| f.borrow().get(i as usize).cloned().unwrap_or_default()),
            _ => self.name(),
        }
    }

    fn parse(s: &str) -> Option<Family> {
        match s.strip_prefix("font:") {
            Some(name) if !name.trim().is_empty() => Some(custom_family(name)),
            Some(_) => None,
            None => FAMILIES.into_iter().chain(KATAGAMI).find(|f| f.name() == s),
        }
    }

    /// Its button's tag while its font has not come (Katagami's five look
    /// alike in sans).
    fn tag(self) -> Option<&'static str> {
        Some(match self {
            Family::KatagamiSans => "S",
            Family::KatagamiRound => "R",
            Family::KatagamiText => "T",
            Family::KatagamiSerif => "Sf",
            Family::KatagamiMono => "M",
            _ => return None,
        })
    }

    /// The CSS family list an SVG names it by.
    fn css(self) -> String {
        match self {
            Family::Sans => "DejaVu Sans, Verdana, sans-serif".into(),
            Family::Serif => "Lora, Georgia, serif".into(),
            Family::Mono => "JetBrains Mono, Menlo, Courier New, monospace".into(),
            Family::Hand => "Caveat, Noteworthy, cursive".into(),
            Family::KatagamiSans => "Katagami Sans, sans-serif".into(),
            Family::KatagamiRound => "Katagami Round, sans-serif".into(),
            Family::KatagamiText => "Katagami Text, sans-serif".into(),
            Family::KatagamiSerif => "Katagami Serif, serif".into(),
            Family::KatagamiMono => "Katagami Mono, monospace".into(),
            Family::Custom(_) => format!("{}, sans-serif", self.label()),
        }
    }

    /// The first of the four PDF fonts it is set in (regular, bold, italic,
    /// bold italic): Helvetica, Times or Courier, the standard ones (an
    /// uploaded font, in Helvetica: it would have to go into the file).
    fn pdf_font(self) -> u8 {
        match self {
            Family::Sans
            | Family::Hand
            | Family::KatagamiSans
            | Family::KatagamiRound
            | Family::KatagamiText
            | Family::Custom(_) => 1,
            Family::Serif | Family::KatagamiSerif => 5,
            Family::Mono | Family::KatagamiMono => 9,
        }
    }
}

/// Katagami's CJK companions: Simplified and Traditional Chinese, Japanese
/// and Korean. Every family falls back to those given, for the characters
/// it lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Cjk {
    Sc,
    Tc,
    Jp,
    Kr,
}

const CJKS: [Cjk; 4] = [Cjk::Sc, Cjk::Tc, Cjk::Jp, Cjk::Kr];

impl Cjk {
    // (`name` and `parse` are a page's: it fetches them by name)
    #[allow(dead_code)]
    fn name(self) -> &'static str {
        match self {
            Cjk::Sc => "cjk-sc",
            Cjk::Tc => "cjk-tc",
            Cjk::Jp => "cjk-jp",
            Cjk::Kr => "cjk-kr",
        }
    }

    #[allow(dead_code)]
    fn parse(s: &str) -> Option<Cjk> {
        CJKS.into_iter().find(|c| c.name() == s)
    }

    fn label(self) -> &'static str {
        match self {
            Cjk::Sc => "SC",
            Cjk::Tc => "TC",
            Cjk::Jp => "JP",
            Cjk::Kr => "KR",
        }
    }

    /// The family name its own glyphs go by (an SVG's, a PDF's).
    fn family(self) -> &'static str {
        match self {
            Cjk::Sc => "Katagami CJK SC",
            Cjk::Tc => "Katagami CJK TC",
            Cjk::Jp => "Katagami CJK JP",
            Cjk::Kr => "Katagami CJK KR",
        }
    }
}

/// Which of the CJK fonts `text` needs: Korean for Hangul, Japanese for
/// kana, and for Chinese characters (and CJK punctuation) alone, `han` —
/// the board's choice of which forms they take.
fn cjk_needs(text: &str, han: Cjk) -> Vec<Cjk> {
    let mut out = Vec::new();
    let mut add = |c: Cjk| {
        if !out.contains(&c) {
            out.push(c);
        }
    };
    for c in text.chars() {
        match c as u32 {
            0xac00..=0xd7af | 0x1100..=0x11ff | 0x3130..=0x318f => add(Cjk::Kr),
            0x3040..=0x30ff | 0x31f0..=0x31ff => add(Cjk::Jp),
            0x3000..=0x303f | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3134f => {
                add(han)
            }
            _ => {}
        }
    }
    out
}

/// A font's files: its upright one, and its italic where it has one apart.
#[derive(Clone)]
struct FontFiles {
    upright: std::sync::Arc<[u8]>,
    italic: Option<std::sync::Arc<[u8]>>,
    /// Its bold, where it has one apart (a static font's).
    bold: Option<std::sync::Arc<[u8]>>,
}

/// Which of a font's files draws `el`, and what is left to make up: the
/// file, the weight to set it at, whether it is slanted (italic without an
/// italic file) and stroked (bold without a bold file or a weight axis).
fn pick_file(files: &FontFiles, el: &Element) -> (std::sync::Arc<[u8]>, f32, bool, bool) {
    let (file, slant) = match (&files.italic, &files.bold) {
        (Some(i), _) if el.italic => (i.clone(), false),
        (_, Some(b)) if el.bold => (b.clone(), el.italic),
        _ => (files.upright.clone(), el.italic),
    };
    let variable = ttf_table(&file, b"fvar").is_some();
    let bold_file = files.bold.as_ref().is_some_and(|b| std::sync::Arc::ptr_eq(b, &file));
    let weight = if el.bold && variable { 700.0 } else { 400.0 };
    (file, weight, slant, el.bold && !variable && !bold_file)
}

/// A TrueType font's table `tag`, from its table directory.
fn ttf_table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let n = u16::from_be_bytes(font.get(4..6)?.try_into().ok()?) as usize;
    (0..n).find_map(|i| {
        let entry = font.get(12 + 16 * i..12 + 16 * (i + 1))?;
        if &entry[..4] != tag {
            return None;
        }
        let at = u32::from_be_bytes(entry[8..12].try_into().ok()?) as usize;
        let len = u32::from_be_bytes(entry[12..16].try_into().ok()?) as usize;
        font.get(at..at + len)
    })
}

/// Whether a font may go into a document: a single font (not a collection)
/// whose licence (its OS/2 `fsType`) is not restricted to the machine it is
/// installed on, nor to its bitmaps.
fn embeddable(font: &[u8]) -> bool {
    if font.starts_with(b"ttcf") {
        return false;
    }
    let fs_type = ttf_table(font, b"OS/2").and_then(|t| t.get(8..10)).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
    let restricted = fs_type & 0x0002 != 0 && fs_type & 0x000c == 0;
    !restricted && fs_type & 0x0200 == 0
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The glyph a TrueType font draws `c` with, by its Unicode `cmap`
/// (format 12, else 4); `None` where it has none.
fn ttf_glyph(font: &[u8], c: char) -> Option<u16> {
    let cmap = ttf_table(font, b"cmap")?;
    let n = be16(cmap, 2)? as usize;
    let subtables: Vec<(u16, u16, usize)> = (0..n)
        .filter_map(|i| Some((be16(cmap, 4 + 8 * i)?, be16(cmap, 6 + 8 * i)?, be32(cmap, 8 + 8 * i)? as usize)))
        .collect();
    let code = c as u32;
    // Full Unicode first, then the Basic Multilingual Plane.
    for &(platform, encoding, at) in &subtables {
        if (platform, encoding) == (3, 10) || (platform == 0 && encoding >= 4) {
            let t = cmap.get(at..)?;
            if be16(t, 0)? == 12 {
                let groups = be32(t, 12)? as usize;
                for g in 0..groups {
                    let (start, end, glyph) = (be32(t, 16 + 12 * g)?, be32(t, 20 + 12 * g)?, be32(t, 24 + 12 * g)?);
                    if (start..=end).contains(&code) {
                        return Some((glyph + code - start) as u16);
                    }
                }
            }
        }
    }
    if code > 0xffff {
        return None;
    }
    for &(platform, encoding, at) in &subtables {
        if (platform, encoding) == (3, 1) || platform == 0 {
            let t = cmap.get(at..)?;
            if be16(t, 0)? != 4 {
                continue;
            }
            let segs = be16(t, 6)? as usize / 2;
            let (ends, starts, deltas, offsets) = (14, 16 + 2 * segs, 16 + 4 * segs, 16 + 6 * segs);
            for i in 0..segs {
                let (end, start) = (be16(t, ends + 2 * i)? as u32, be16(t, starts + 2 * i)? as u32);
                if code < start || code > end {
                    continue;
                }
                let delta = be16(t, deltas + 2 * i)?;
                let offset = be16(t, offsets + 2 * i)? as usize;
                let glyph = if offset == 0 {
                    (code as u16).wrapping_add(delta)
                } else {
                    let at = offsets + 2 * i + offset + 2 * (code - start) as usize;
                    match be16(t, at)? {
                        0 => 0,
                        g => g.wrapping_add(delta),
                    }
                };
                return (glyph != 0).then_some(glyph);
            }
        }
    }
    None
}

/// A glyph's advance in thousandths of the type size, by `hmtx`.
fn ttf_advance(font: &[u8], glyph: u16) -> Option<f32> {
    let units = be16(ttf_table(font, b"head")?, 18)? as f32;
    let metrics = be16(ttf_table(font, b"hhea")?, 34)? as usize;
    let hmtx = ttf_table(font, b"hmtx")?;
    let i = (glyph as usize).min(metrics.saturating_sub(1));
    Some(be16(hmtx, 4 * i)? as f32 * 1000.0 / units)
}

/// `font` set at `weight` (where it has a weight axis) and cut to the glyphs
/// `chars` are drawn with: what an export embeds — kilobytes, not the
/// megabytes of the whole variable font, and drawn at the weight shown, not
/// at the font's default (which readers draw, and some fonts', Katagami's
/// CJK, is its Thin). The whole file where it can't be cut.
fn export_font(font: &[u8], weight: f32, chars: impl IntoIterator<Item = char>) -> Vec<u8> {
    let variations: Vec<([u8; 4], f32)> =
        if ttf_table(font, b"fvar").is_some() { vec![(*b"wght", weight)] } else { Vec::new() };
    let keep: Vec<u16> = chars.into_iter().chain([' ']).filter_map(|c| ttf_glyph(font, c)).collect();
    threers::font::subset::instance_subset(font, &variations, &keep).unwrap_or_else(|_| font.to_vec())
}

/// The widths of the standard PDF fonts' WinAnsi characters (32 to 255), in
/// thousandths: Helvetica, its bold, and Times in its four (Adobe's core
/// metrics; Helvetica's oblique faces are as wide as its upright, Courier's
/// every character 600). A text a PDF sets in one is scaled to the width the
/// board measured it at, so it sits where the screen has it.
const PDF_WIDTHS: [[u16; 224]; 6] = [
    // Helvetica
    [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
        556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
        1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
        667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
        333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
        556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 0,
        556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0,
        0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667,
        278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,
        400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,
        667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
        722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
        556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
        556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
    ],
    // Helvetica-Bold
    [
        278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
        556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
        975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
        667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
        333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
        611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584, 0,
        556, 0, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0,
        0, 278, 278, 500, 500, 350, 556, 1000, 333, 1000, 556, 333, 944, 0, 500, 667,
        278, 333, 556, 556, 556, 556, 280, 556, 333, 737, 370, 556, 584, 333, 737, 333,
        400, 584, 333, 333, 333, 611, 556, 278, 333, 333, 365, 556, 834, 834, 834, 611,
        722, 722, 722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
        722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
        556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278, 278,
        611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556,
    ],
    // Times-Roman
    [
        250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278,
        500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444,
        921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722,
        556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500,
        333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500,
        500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541, 0,
        500, 0, 333, 500, 444, 1000, 500, 500, 333, 1000, 556, 333, 889, 0, 611, 0,
        0, 333, 333, 444, 444, 350, 500, 1000, 333, 980, 389, 333, 722, 0, 444, 722,
        250, 333, 500, 500, 500, 500, 200, 500, 333, 760, 276, 500, 564, 333, 760, 333,
        400, 564, 333, 333, 333, 500, 453, 250, 333, 333, 310, 500, 750, 750, 750, 444,
        722, 722, 722, 722, 722, 722, 889, 667, 611, 611, 611, 611, 333, 333, 333, 333,
        722, 722, 722, 722, 722, 722, 722, 564, 722, 722, 722, 722, 722, 722, 556, 500,
        444, 444, 444, 444, 444, 444, 667, 444, 444, 444, 444, 444, 278, 278, 278, 278,
        500, 500, 500, 500, 500, 500, 500, 564, 500, 500, 500, 500, 500, 500, 500, 500,
    ],
    // Times-Bold
    [
        250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278,
        500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500,
        930, 722, 667, 722, 722, 667, 611, 778, 778, 389, 500, 778, 667, 944, 722, 778,
        611, 778, 722, 556, 667, 722, 722, 1000, 722, 722, 667, 333, 278, 333, 581, 500,
        333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556, 278, 833, 556, 500,
        556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520, 0,
        500, 0, 333, 500, 500, 1000, 500, 500, 333, 1000, 556, 333, 1000, 0, 667, 0,
        0, 333, 333, 500, 500, 350, 500, 1000, 333, 1000, 389, 333, 722, 0, 444, 722,
        250, 333, 500, 500, 500, 500, 220, 500, 333, 747, 300, 500, 570, 333, 747, 333,
        400, 570, 333, 333, 333, 556, 540, 250, 333, 333, 330, 500, 750, 750, 750, 500,
        722, 722, 722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 389, 389, 389, 389,
        722, 722, 778, 778, 778, 778, 778, 570, 778, 722, 722, 722, 722, 722, 611, 556,
        500, 500, 500, 500, 500, 500, 722, 444, 444, 444, 444, 444, 278, 278, 278, 278,
        500, 556, 500, 500, 500, 500, 500, 570, 500, 556, 556, 556, 556, 500, 556, 500,
    ],
    // Times-Italic
    [
        250, 333, 420, 500, 500, 833, 778, 214, 333, 333, 500, 675, 250, 333, 250, 278,
        500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 333, 333, 675, 675, 675, 500,
        920, 611, 611, 667, 722, 611, 611, 722, 722, 333, 444, 667, 556, 833, 667, 722,
        611, 722, 611, 500, 556, 722, 611, 833, 611, 556, 556, 389, 278, 389, 422, 500,
        333, 500, 500, 444, 500, 444, 278, 500, 500, 278, 278, 444, 278, 722, 500, 500,
        500, 500, 389, 389, 278, 500, 444, 667, 444, 444, 389, 400, 275, 400, 541, 0,
        500, 0, 333, 500, 556, 889, 500, 500, 333, 1000, 500, 333, 944, 0, 556, 0,
        0, 333, 333, 556, 556, 350, 500, 889, 333, 980, 389, 333, 667, 0, 389, 556,
        250, 389, 500, 500, 500, 500, 275, 500, 333, 760, 276, 500, 675, 333, 760, 333,
        400, 675, 333, 333, 333, 500, 523, 250, 333, 333, 310, 500, 750, 750, 750, 500,
        611, 611, 611, 611, 611, 611, 889, 667, 611, 611, 611, 611, 333, 333, 333, 333,
        722, 667, 722, 722, 722, 722, 722, 675, 722, 722, 722, 722, 722, 556, 611, 500,
        500, 500, 500, 500, 500, 500, 667, 444, 444, 444, 444, 444, 278, 278, 278, 278,
        500, 500, 500, 500, 500, 500, 500, 675, 500, 500, 500, 500, 500, 444, 500, 444,
    ],
    // Times-BoldItalic
    [
        250, 389, 555, 500, 500, 833, 778, 278, 333, 333, 500, 570, 250, 333, 250, 278,
        500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500,
        832, 667, 667, 667, 722, 667, 667, 722, 778, 389, 500, 667, 611, 889, 722, 722,
        611, 722, 667, 556, 611, 722, 667, 889, 667, 611, 611, 333, 278, 333, 570, 500,
        333, 500, 500, 444, 500, 444, 333, 500, 556, 278, 278, 500, 278, 778, 556, 500,
        500, 500, 389, 389, 278, 556, 444, 667, 500, 444, 389, 348, 220, 348, 570, 0,
        500, 0, 333, 500, 500, 1000, 500, 500, 333, 1000, 556, 333, 944, 0, 611, 0,
        0, 333, 333, 500, 500, 350, 500, 1000, 333, 1000, 389, 333, 722, 0, 389, 611,
        250, 389, 500, 500, 500, 500, 220, 500, 333, 747, 266, 500, 606, 333, 747, 333,
        400, 570, 333, 333, 333, 576, 500, 250, 333, 333, 300, 500, 750, 750, 750, 500,
        667, 667, 667, 667, 667, 667, 944, 667, 667, 667, 667, 667, 389, 389, 389, 389,
        722, 722, 722, 722, 722, 722, 722, 570, 722, 722, 722, 722, 722, 611, 611, 500,
        500, 500, 500, 500, 500, 500, 722, 444, 444, 444, 444, 444, 278, 278, 278, 278,
        500, 556, 500, 500, 500, 500, 500, 570, 500, 556, 556, 556, 556, 444, 500, 444,
    ],
];

/// The standard PDF fonts, by their numbers 1 to 12: Helvetica, Times and
/// Courier, each regular, bold, italic and bold italic.
const STANDARD_FONTS: [&str; 12] = [
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
];

/// `text`'s width in standard PDF font `face` (1 to 12: Helvetica, Times
/// and Courier in their four), in thousandths of its size.
fn standard_width(face: usize, text: &str) -> f32 {
    let table = match face {
        1 | 3 => Some(0),
        2 | 4 => Some(1),
        5..=8 => Some(face - 3),
        _ => None,
    };
    text.chars()
        .map(|c| {
            let code = if c.is_ascii() && c >= ' ' { c as u32 } else { winansi(c).unwrap_or('?' as u32) };
            match table {
                Some(t) => PDF_WIDTHS[t][(code.clamp(32, 255) - 32) as usize] as f32,
                None => 600.0,
            }
        })
        .sum()
}

/// Lining up or spacing out what is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    /// The gaps between them made equal, across or down.
    SpreadX,
    SpreadY,
}

const ARRANGES: [Arrange; 8] = [
    Arrange::Left,
    Arrange::Center,
    Arrange::Right,
    Arrange::Top,
    Arrange::Middle,
    Arrange::Bottom,
    Arrange::SpreadX,
    Arrange::SpreadY,
];

/// A text's emphasis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TextFlag {
    Bold,
    Italic,
    Underline,
}

/// What an arrow (or a line) ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Heads {
    /// An open arrowhead at the end.
    Arrow,
    /// A filled triangle at the end.
    Triangle,
    /// A dot at the end.
    Dot,
    /// A bar across the end.
    Bar,
    /// Open arrowheads at both ends.
    Both,
    None,
}

impl Heads {
    fn name(self) -> &'static str {
        match self {
            Heads::Arrow => "arrow",
            Heads::Triangle => "triangle",
            Heads::Dot => "dot",
            Heads::Bar => "bar",
            Heads::Both => "both",
            Heads::None => "none",
        }
    }

    fn parse(s: &str) -> Option<Heads> {
        HEADS.into_iter().find(|h| h.name() == s)
    }

    /// What a new element of `kind` ends in, and one from a file that
    /// predates heads.
    fn of(kind: Kind) -> Heads {
        if kind == Kind::Arrow { Heads::Arrow } else { Heads::None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tool {
    Select,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
    Hand,
}

/// The toolbar, in order, with each tool's letter. Its number is its place.
const TOOLS: [(Tool, &str); 9] = [
    (Tool::Select, "v"),
    (Tool::Rectangle, "r"),
    (Tool::Diamond, "d"),
    (Tool::Ellipse, "o"),
    (Tool::Arrow, "a"),
    (Tool::Line, "l"),
    (Tool::Freedraw, "p"),
    (Tool::Text, "t"),
    (Tool::Hand, "h"),
];

impl Tool {
    fn creates(self) -> Option<Kind> {
        Some(match self {
            Tool::Rectangle => Kind::Rectangle,
            Tool::Diamond => Kind::Diamond,
            Tool::Ellipse => Kind::Ellipse,
            Tool::Arrow => Kind::Arrow,
            Tool::Line => Kind::Line,
            Tool::Freedraw => Kind::Freedraw,
            Tool::Text => Kind::Text,
            Tool::Select | Tool::Hand => return None,
        })
    }
}

/// One thing on the board.
#[derive(Clone, Debug, PartialEq)]
struct Element {
    id: u64,
    kind: Kind,
    /// Top-left for a box or text; for a path, what its points are relative to.
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    points: Vec<Vector2>,
    stroke: u32,
    background: Option<u32>,
    fill: Fill,
    stroke_width: f32,
    roughness: f32,
    seed: u64,
    version: u32,
    deleted: bool,
    /// The shapes an arrow's ends are attached to.
    start_bind: Option<u64>,
    end_bind: Option<u64>,
    /// The shape a text is the label of.
    container: Option<u64>,
    text: String,
    font_size: f32,
    /// What an arrow or a line ends in.
    heads: Heads,
    /// An arrow or line routed in right angles between its ends (laid out
    /// again whenever they move), rather than through its own points.
    elbow: bool,
    /// Where on its shape each end is held, as fractions of the shape's box
    /// (`[1, 0.5]`: the middle of its right side), when snapped to a
    /// connector; else the end finds its own place on the outline.
    start_anchor: Option<[f32; 2]>,
    end_anchor: Option<[f32; 2]>,
    /// A text's formatting: emphasis, and where its lines sit.
    bold: bool,
    italic: bool,
    underline: bool,
    align: Align,
    family: Family,
    /// Turned about the middle of its box, in radians, clockwise on the
    /// board (a shape's or a text's; a line's turns are its points').
    angle: f32,
    /// A picture's file.
    image: Option<ImageRef>,
    /// The group it is one of, if any: selected, moved, turned and copied
    /// together.
    group: Option<u64>,
    /// Hidden: not drawn, exported, picked or held to (a label as its shape).
    hidden: bool,
    /// Locked: drawn, but not picked on the board, so it stays as it is.
    locked: bool,
}

impl Element {
    /// The middle of its box, which it turns about.
    fn pivot(&self) -> Vector2 {
        Vector2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    /// `p` on the board in its own frame: as if it were not turned.
    fn to_local(&self, p: Vector2) -> Vector2 {
        if self.angle == 0.0 {
            return p;
        }
        let c = self.pivot();
        c + turn(p - c, -self.angle)
    }

    /// A point of its own frame on the board.
    fn to_world(&self, p: Vector2) -> Vector2 {
        if self.angle == 0.0 {
            return p;
        }
        let c = self.pivot();
        c + turn(p - c, self.angle)
    }

    fn flag(&self, flag: TextFlag) -> bool {
        match flag {
            TextFlag::Bold => self.bold,
            TextFlag::Italic => self.italic,
            TextFlag::Underline => self.underline,
        }
    }

    fn set_flag(&mut self, flag: TextFlag, on: bool) {
        match flag {
            TextFlag::Bold => self.bold = on,
            TextFlag::Italic => self.italic = on,
            TextFlag::Underline => self.underline = on,
        }
    }

    fn origin(&self) -> Vector2 {
        Vector2::new(self.x, self.y)
    }

    fn start(&self) -> Vector2 {
        self.origin() + self.points[0]
    }

    fn end(&self) -> Vector2 {
        self.origin() + *self.points.last().unwrap()
    }

    /// The axis-aligned box it covers, in board units.
    fn bounds(&self) -> (Vector2, Vector2) {
        if self.kind.is_path() && !self.points.is_empty() {
            // The line as drawn: a curve reaches past its points.
            let line = path_curve(self);
            let (mut lo, mut hi) = (line[0], line[0]);
            for p in &line {
                lo = Vector2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vector2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            (self.origin() + lo, self.origin() + hi)
        } else if self.angle != 0.0 {
            // Turned: the box round its corners.
            let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                .map(|(u, v)| self.to_world(Vector2::new(self.x + self.w * u, self.y + self.h * v)));
            let lo = corners.iter().fold(corners[0], |a, b| Vector2::new(a.x.min(b.x), a.y.min(b.y)));
            let hi = corners.iter().fold(corners[0], |a, b| Vector2::new(a.x.max(b.x), a.y.max(b.y)));
            (lo, hi)
        } else {
            (self.origin(), Vector2::new(self.x + self.w, self.y + self.h))
        }
    }

    fn center(&self) -> Vector2 {
        let (lo, hi) = self.bounds();
        (lo + hi) * 0.5
    }

    /// What its generated strokes depend on. Position is not part of it, so
    /// moving an element keeps both of its caches.
    fn shape_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.kind.hash(&mut h);
        for v in [self.w, self.h, self.stroke_width, self.roughness, self.angle] {
            v.to_bits().hash(&mut h);
        }
        for p in &self.points {
            (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
        }
        (self.stroke, self.background, self.fill, self.seed, self.heads, self.elbow).hash(&mut h);
        h.finish()
    }
}

/// A picture's file, as it came (a PNG or a JPEG), and a number that tells
/// it from others (its contents' hash): copies share the file.
#[derive(Clone)]
struct ImageRef {
    id: u64,
    bytes: std::sync::Arc<[u8]>,
}

impl ImageRef {
    fn new(bytes: &[u8]) -> ImageRef {
        let mut h = DefaultHasher::new();
        bytes.hash(&mut h);
        ImageRef { id: h.finish(), bytes: bytes.into() }
    }

    fn is_jpeg(&self) -> bool {
        self.bytes.starts_with(&[0xff, 0xd8, 0xff])
    }

    /// Its pixels: width, height and RGBA.
    fn decode(&self) -> Result<(u32, u32, Vec<u8>), String> {
        if self.is_jpeg() {
            let i = threers::utils::jpeg::decode_jpeg(&self.bytes)?;
            Ok((i.width, i.height, i.rgba))
        } else {
            let i = threers::utils::png::decode_png(&self.bytes)?;
            Ok((i.width, i.height, i.rgba))
        }
    }
}

impl PartialEq for ImageRef {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for ImageRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageRef({:016x}, {} bytes)", self.id, self.bytes.len())
    }
}

/// `v` turned by `angle` radians (clockwise on the board, y down).
fn turn(v: Vector2, angle: f32) -> Vector2 {
    let (s, c) = angle.sin_cos();
    Vector2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// What new elements are drawn with, as the panel last set it.
#[derive(Clone, Copy)]
struct Style {
    stroke: u32,
    background: Option<u32>,
    fill: Fill,
    width: f32,
    roughness: f32,
    font_size: f32,
    heads: Heads,
    elbow: bool,
    bold: bool,
    italic: bool,
    underline: bool,
    /// Free text's; a label starts centred.
    align: Align,
    family: Family,
}

// ---------------------------------------------------------------------------
// The hand-drawn look

/// An element's generated geometry, in its own coordinates (its origin at 0).
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    /// Polygons filled solid, in the background colour.
    fills: Vec<Vec<Vector2>>,
    /// Hatch lines, dashes or dots, in the background colour.
    hatch: Vec<Vec<Vector2>>,
    /// The weight `hatch` is drawn at, in board units.
    hatch_weight: f32,
    /// The outline, in the stroke colour.
    strokes: Vec<Vec<Vector2>>,
    /// Polygons filled in the stroke colour (a filled arrowhead, a dot).
    ink: Vec<Vec<Vector2>>,
    /// A pencil stroke: its centre line, each point with the stroke's
    /// half-width there, drawn as one tapering line.
    brush: Vec<(Vector2, f32)>,
    lo: Vector2,
    hi: Vector2,
}

fn jitter(rng: &mut Rng, amount: f32) -> Vector2 {
    Vector2::new(rng.range(-amount, amount), rng.range(-amount, amount))
}

/// A line as a hand draws it: its ends wander a little and it bows, and with
/// `double` it is gone over twice, the second time more carefully.
fn rough_line(rng: &mut Rng, a: Vector2, b: Vector2, roughness: f32, double: bool, out: &mut Vec<Vec<Vector2>>) {
    let len = a.distance_to(b);
    if roughness <= 0.0 || len < 1e-3 {
        out.push(vec![a, b]);
        return;
    }
    // A long line wanders proportionally less, or a page-wide one looks drunk.
    let gain = if len < 200.0 {
        1.0
    } else if len > 500.0 {
        0.4
    } else {
        1.0 - (len - 200.0) / 300.0 * 0.6
    };
    let offset = (1.6 * roughness * gain).min(len * 0.2);
    let normal = Vector2::new(a.y - b.y, b.x - a.x) * (1.0 / len);
    for pass in 0..if double { 2 } else { 1 } {
        let o = if pass == 0 { offset } else { offset * 0.6 };
        let a2 = a + jitter(rng, o);
        let b2 = b + jitter(rng, o);
        let bow = rng.range(-1.0, 1.0) * roughness * (len * 0.02).min(8.0);
        let control = a2.lerp(b2, rng.range(0.35, 0.65)) + normal * bow + jitter(rng, o);
        // At least nine points: the overlay files a longer polyline's segments
        // by tile, so a hatch line across a big shape is not a pixel-by-segment
        // loop over its whole bounding box.
        let steps = ((len / 6.0) as usize).clamp(9, 48);
        out.push(
            (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    a2 * (u * u) + control * (2.0 * u * t) + b2 * (t * t)
                })
                .collect(),
        );
    }
}

/// A fill other than solid across `polygon`, as hatch polylines (a dot is a
/// polyline too short to see but for its round ends), `gap` apart.
fn fill_pattern(rng: &mut Rng, polygon: &[Vector2], fill: Fill, gap: f32, roughness: f32, out: &mut Vec<Vec<Vector2>>) {
    match fill {
        Fill::Solid => {}
        Fill::Hachure | Fill::CrossHatch => {
            let mut lines = hatch_lines(polygon, -41.0, gap);
            if fill == Fill::CrossHatch {
                lines.extend(hatch_lines(polygon, 49.0, gap));
            }
            for (a, b) in lines {
                rough_line(rng, a, b, roughness, false, out);
            }
        }
        Fill::Dashed => {
            let (dash, space) = (gap * 1.2, gap * 0.8);
            for (a, b) in hatch_lines(polygon, -41.0, gap) {
                let len = a.distance_to(b);
                let mut t = rng.range(0.0, space);
                while t < len {
                    let end = (t + dash).min(len);
                    if end - t > dash * 0.3 {
                        rough_line(rng, a.lerp(b, t / len), a.lerp(b, end / len), roughness * 0.5, false, out);
                    }
                    t = end + space;
                }
            }
        }
        Fill::Zigzag => {
            // Each line a zigzag across where a hatch line would run, kept
            // in from its ends so the points stay inside.
            let (step, amp) = (gap * 0.9, gap * 0.45);
            for (a, b) in hatch_lines(polygon, -41.0, gap * 1.8) {
                let len = a.distance_to(b);
                if len < step * 2.0 {
                    continue;
                }
                let d = (b - a) * (1.0 / len);
                let n = Vector2::new(-d.y, d.x);
                let (a, len) = (a + d * amp, len - 2.0 * amp);
                let k = (len / step).floor().max(1.0) as usize;
                let line: Vec<Vector2> = (0..=k)
                    .map(|i| {
                        let side = if i % 2 == 0 { amp } else { -amp };
                        a + d * (len * i as f32 / k as f32) + n * side + jitter(rng, roughness * 0.6)
                    })
                    .collect();
                out.push(line);
            }
        }
        Fill::Dots => {
            let spacing = gap * 1.4;
            for (row, (a, b)) in hatch_lines(polygon, -41.0, spacing).into_iter().enumerate() {
                let len = a.distance_to(b);
                // Staggered row to row, so the dots sit in a lattice.
                let mut t = if row % 2 == 0 { spacing * 0.5 } else { spacing };
                while t < len - spacing * 0.25 {
                    let p = a.lerp(b, t / len) + jitter(rng, roughness * 0.8);
                    out.push(vec![p, p + Vector2::new(0.01, 0.0)]);
                    t += spacing;
                }
            }
        }
    }
}

/// An open Catmull-Rom curve through `points`, `per` samples a span.
fn catmull_rom(points: &[Vector2], per: usize) -> Vec<Vector2> {
    let n = points.len();
    let at = |i: isize| points[i.clamp(0, n as isize - 1) as usize];
    let mut out = Vec::with_capacity(n * per + 1);
    for i in 0..n as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for s in 0..per {
            let t = s as f32 / per as f32;
            let (t2, t3) = (t * t, t * t * t);
            out.push(
                (p1 * 2.0
                    + (p2 - p0) * t
                    + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
                    + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3)
                    * 0.5,
            );
        }
    }
    out.push(points[n - 1]);
    out
}

/// An ellipse as a hand draws it: the radius drifts as it goes round, and the
/// end runs past the start instead of meeting it.
fn rough_ellipse(rng: &mut Rng, c: Vector2, rx: f32, ry: f32, roughness: f32, out: &mut Vec<Vec<Vector2>>) {
    let perimeter = std::f32::consts::TAU * ((rx * rx + ry * ry) * 0.5).sqrt();
    let steps = ((perimeter / 16.0) as usize).clamp(10, 56);
    for pass in 0..if roughness > 0.0 { 2 } else { 1 } {
        let start = rng.range(0.0, std::f32::consts::TAU);
        let overshoot = if roughness > 0.0 {
            rng.range(0.1, 0.35) * roughness.min(1.5)
        } else {
            0.0
        };
        let sweep = std::f32::consts::TAU + overshoot;
        let wobble = roughness * if pass == 0 { 1.6 } else { 1.0 };
        let (sx, sy) = (
            1.0 + rng.range(-0.02, 0.02) * roughness,
            1.0 + rng.range(-0.02, 0.02) * roughness,
        );
        let k = ((steps as f32) * sweep / std::f32::consts::TAU).ceil() as usize;
        let controls: Vec<Vector2> = (0..=k)
            .map(|i| {
                let th = start + sweep * i as f32 / k as f32;
                let dr = rng.range(-wobble, wobble);
                Vector2::new(c.x + (rx * sx + dr) * th.cos(), c.y + (ry * sy + dr) * th.sin())
            })
            .collect();
        out.push(catmull_rom(&controls, 4));
    }
}

/// Parallel lines across a polygon at `degrees`, `gap` apart, as segments.
fn hatch_lines(polygon: &[Vector2], degrees: f32, gap: f32) -> Vec<(Vector2, Vector2)> {
    let (s, c) = degrees.to_radians().sin_cos();
    // Turned so the lines are horizontal, scanned, and turned back.
    let turned: Vec<Vector2> = polygon
        .iter()
        .map(|p| Vector2::new(p.x * c + p.y * s, -p.x * s + p.y * c))
        .collect();
    let back = |x: f32, y: f32| Vector2::new(x * c - y * s, x * s + y * c);
    let lo = turned.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let hi = turned.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let mut out = Vec::new();
    let mut y = lo + gap * 0.5;
    while y < hi {
        let mut xs: Vec<f32> = Vec::new();
        for i in 0..turned.len() {
            let (p, q) = (turned[i], turned[(i + 1) % turned.len()]);
            if (p.y <= y) != (q.y <= y) {
                xs.push(p.x + (y - p.y) / (q.y - p.y) * (q.x - p.x));
            }
        }
        xs.sort_by(f32::total_cmp);
        for pair in xs.as_chunks::<2>().0 {
            out.push((back(pair[0], y), back(pair[1], y)));
        }
        y += gap;
    }
    out
}

/// Chaikin's corner cutting: a pointer's samples as a smooth stroke.
fn smooth(points: &[Vector2]) -> Vec<Vector2> {
    let mut pts = points.to_vec();
    for _ in 0..2 {
        if pts.len() < 3 {
            break;
        }
        let mut next = vec![pts[0]];
        for w in pts.windows(2) {
            next.push(w[0].lerp(w[1], 0.25));
            next.push(w[0].lerp(w[1], 0.75));
        }
        next.push(*pts.last().unwrap());
        pts = next;
    }
    pts
}

/// How far an elbow arrow leaves a shape, and passes round one, in board
/// units.
const ELBOW_PAD: f32 = 20.0;

/// The side of `el`'s box facing `toward`: the point a little outside its
/// middle, and the direction out of it.
fn facing_side(el: &Element, toward: Vector2) -> (Vector2, Vector2) {
    // (in its own frame, then turned as it is)
    let c = el.pivot();
    let (hw, hh) = ((el.w * 0.5).max(1e-3), (el.h * 0.5).max(1e-3));
    let v = el.to_local(toward) - c;
    let out = if v.x.abs() * hh >= v.y.abs() * hw {
        Vector2::new(v.x.signum(), 0.0)
    } else {
        Vector2::new(0.0, v.y.signum())
    };
    let at = c + Vector2::new(out.x * (hw + GAP), out.y * (hh + GAP));
    (el.to_world(at), turn(out, el.angle))
}

/// The connectors a shape offers an arrow, as anchors (fractions of its
/// box): the middles of its sides (top, right, bottom, left), then its
/// corners — a box's own, the points at 45° round an ellipse, the middles of
/// a diamond's slanting edges (its own corners are its sides' middles).
fn connectors(el: &Element) -> Vec<[f32; 2]> {
    let mut out = vec![[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]];
    let d = std::f32::consts::FRAC_1_SQRT_2 * 0.5;
    out.extend(match el.kind {
        Kind::Ellipse => [[0.5 + d, 0.5 - d], [0.5 + d, 0.5 + d], [0.5 - d, 0.5 + d], [0.5 - d, 0.5 - d]],
        Kind::Diamond => [[0.75, 0.25], [0.75, 0.75], [0.25, 0.75], [0.25, 0.25]],
        _ => [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
    });
    out
}

/// A connector's place on the board.
fn connector_point(el: &Element, anchor: [f32; 2]) -> Vector2 {
    if el.kind.is_path() {
        let (lo, hi) = el.bounds();
        return Vector2::new(lo.x + (hi.x - lo.x) * anchor[0], lo.y + (hi.y - lo.y) * anchor[1]);
    }
    // Its box's, turned as it is.
    el.to_world(Vector2::new(el.x + el.w * anchor[0], el.y + el.h * anchor[1]))
}

/// Where an end held at `anchor` on `el` goes, a little outside its outline,
/// and the direction straight out of the shape there (diagonal at a box's
/// corner, square to the curve on an ellipse): the way its outline's
/// distance grows.
fn anchored(el: &Element, anchor: [f32; 2]) -> (Vector2, Vector2) {
    let at = connector_point(el, anchor);
    let h = 0.5;
    let f = |dx: f32, dy: f32| outline_distance(el, at + Vector2::new(dx, dy));
    let g = Vector2::new(f(h, 0.0) - f(-h, 0.0), f(0.0, h) - f(0.0, -h));
    let len = g.length();
    let mut out = if len > 1e-6 { g * (1.0 / len) } else { main_axis(at - el.center()) };
    // Straight along an axis where it nearly is.
    for v in [&mut out.x, &mut out.y] {
        if v.abs() < 1e-3 {
            *v = 0.0;
        }
    }
    let out = out * (1.0 / out.length().max(1e-6));
    (at + out * GAP, out)
}

/// The axis-aligned way out for an elbow leaving along `out`: itself if it
/// runs along an axis, else whichever of its two axes heads more towards
/// `toward` (from a corner, along one of its sides).
fn elbow_out(out: Vector2, from: Vector2, toward: Vector2) -> Vector2 {
    if out.x == 0.0 || out.y == 0.0 {
        return main_axis(out);
    }
    let (across, down) = (Vector2::new(out.x.signum(), 0.0), Vector2::new(0.0, out.y.signum()));
    let to = toward - from;
    if across.dot(to) >= down.dot(to) { across } else { down }
}

/// The axis `v` mostly runs along, as a unit step.
fn main_axis(v: Vector2) -> Vector2 {
    if v.x.abs() >= v.y.abs() {
        Vector2::new(if v.x < 0.0 { -1.0 } else { 1.0 }, 0.0)
    } else {
        Vector2::new(0.0, if v.y < 0.0 { -1.0 } else { 1.0 })
    }
}

/// Whether the axis-aligned segment `a`–`b` passes through the box
/// `(lo, hi)` (touching its edge is not passing through).
fn crosses_box(a: Vector2, b: Vector2, (lo, hi): (Vector2, Vector2)) -> bool {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    x1 > lo.x && x0 < hi.x && y1 > lo.y && y0 < hi.y
}

/// `points` without repeats and without points in the middle of a straight run.
fn tidy(points: Vec<Vector2>) -> Vec<Vector2> {
    let mut out: Vec<Vector2> = Vec::new();
    for p in points {
        if out.last().is_some_and(|q| q.distance_to(p) < 1e-3) {
            continue;
        }
        if out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let straight = ((b - a).x * (p - b).y - (b - a).y * (p - b).x).abs() < 1e-3;
            if straight && (b - a).dot(p - b) >= 0.0 {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// A path in right angles from `s`, leaving along `out_s`, to `e`, arriving
/// against `out_e` (the way out of what it ends on), round the boxes of the
/// shapes it joins: straight out a little from each, then an L, a Z or a U
/// between them, whichever turns least and runs shortest without passing
/// through a box or doubling back.
fn elbow_route(
    s: Vector2,
    out_s: Vector2,
    e: Vector2,
    out_e: Vector2,
    boxes: &[(Vector2, Vector2)],
) -> Vec<Vector2> {
    let (s1, e1) = (s + out_s * ELBOW_PAD, e + out_e * ELBOW_PAD);
    let (mx, my) = ((s1.x + e1.x) * 0.5, (s1.y + e1.y) * 0.5);
    let v = Vector2::new;
    // (in order of preference where they cost the same: turning halfway)
    let mut middles = vec![
        vec![v(mx, s1.y), v(mx, e1.y)],
        vec![v(s1.x, my), v(e1.x, my)],
        vec![v(e1.x, s1.y)],
        vec![v(s1.x, e1.y)],
    ];
    // Round the shapes: above, below, left or right of both.
    let pad = ELBOW_PAD;
    let ys = boxes.iter().flat_map(|b| [b.0.y, b.1.y]).chain([s1.y, e1.y]);
    let xs = boxes.iter().flat_map(|b| [b.0.x, b.1.x]).chain([s1.x, e1.x]);
    let (top, bottom) = (ys.clone().fold(f32::MAX, f32::min) - pad, ys.fold(f32::MIN, f32::max) + pad);
    let (left, right) = (xs.clone().fold(f32::MAX, f32::min) - pad, xs.fold(f32::MIN, f32::max) + pad);
    for y in [top, bottom] {
        middles.push(vec![v(s1.x, y), v(e1.x, y)]);
    }
    for x in [left, right] {
        middles.push(vec![v(x, s1.y), v(x, e1.y)]);
    }
    let inflated: Vec<(Vector2, Vector2)> =
        boxes.iter().map(|&(lo, hi)| (lo - v(pad * 0.5, pad * 0.5), hi + v(pad * 0.5, pad * 0.5))).collect();
    let cost = |path: &[Vector2]| -> f32 {
        let n = path.len();
        let mut cost = 0.0;
        for (i, w) in path.windows(2).enumerate() {
            cost += w[0].distance_to(w[1]);
            // The stretches out of and into the shapes start at them.
            if i > 0 && i + 2 < n && inflated.iter().any(|&b| crosses_box(w[0], w[1], b)) {
                cost += 1e6;
            }
        }
        for w in path.windows(3) {
            let (a, b) = (w[1] - w[0], w[2] - w[1]);
            if a.dot(b) < 0.0 {
                cost += 1e5; // doubling back
            }
        }
        cost + (n as f32 - 2.0) * 30.0
    };
    middles
        .into_iter()
        .map(|m| tidy(std::iter::once(s).chain([s1]).chain(m).chain([e1, e]).collect()))
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
        .unwrap()
}

/// A path's line in its own coordinates, as drawn: a pencil stroke
/// smoothed, an arrow or line with bends a curve through them, else its
/// points.
fn path_curve(el: &Element) -> Vec<Vector2> {
    match el.kind {
        Kind::Freedraw => smooth(&el.points),
        Kind::Arrow | Kind::Line if el.points.len() > 2 && !el.elbow => catmull_rom(&el.points, 12),
        _ => el.points.clone(),
    }
}

/// The point halfway along a path as drawn, on the board: where an arrow's
/// or line's label goes.
fn path_middle(el: &Element) -> Vector2 {
    let curve = path_curve(el);
    let length: f32 = curve.windows(2).map(|w| w[0].distance_to(w[1])).sum();
    el.origin() + back_along(&curve, false, length * 0.5)
}

/// A curve through `points` as a hand draws it: gone over twice, each time
/// through points that wander a little.
fn rough_curve(rng: &mut Rng, points: &[Vector2], roughness: f32, out: &mut Vec<Vec<Vector2>>) {
    let passes = if roughness > 0.0 { 2 } else { 1 };
    for pass in 0..passes {
        let wander = roughness * if pass == 0 { 1.4 } else { 0.8 };
        let through: Vec<Vector2> = points.iter().map(|&p| p + jitter(rng, wander)).collect();
        out.push(catmull_rom(&through, 12));
    }
}

/// The point `distance` back along `curve` from its end (`end`), or from
/// its start: where an arrowhead's sides go back to.
fn back_along(curve: &[Vector2], end: bool, distance: f32) -> Vector2 {
    let pts: Vec<Vector2> = if end { curve.iter().rev().copied().collect() } else { curve.to_vec() };
    let mut left = distance;
    for w in pts.windows(2) {
        let d = w[0].distance_to(w[1]);
        if d >= left && d > 0.0 {
            return w[0].lerp(w[1], left / d);
        }
        left -= d;
    }
    *pts.last().unwrap()
}

/// An arrowhead of `el`'s kind at the end of `curve` (`end`), or its start,
/// pointing along the line there.
fn head(rng: &mut Rng, el: &Element, curve: &[Vector2], end: bool, shape: &mut Shape) {
    let length: f32 = curve.windows(2).map(|w| w[0].distance_to(w[1])).sum();
    if length < 1e-3 {
        return;
    }
    let tip = if end { *curve.last().unwrap() } else { curve[0] };
    let size = (12.0 + 2.5 * el.stroke_width).min(length * 0.4);
    let back = back_along(curve, end, size);
    let d = tip - back;
    let Some(d) = (d.length() > 1e-4).then(|| d * (1.0 / d.length())) else { return };
    let turn = |deg: f32| {
        let (s, c) = deg.to_radians().sin_cos();
        Vector2::new(d.x * c - d.y * s, d.x * s + d.y * c)
    };
    let r = el.roughness;
    match el.heads {
        Heads::Arrow | Heads::Both => {
            for angle in [25.0, -25.0] {
                rough_line(rng, tip - turn(angle) * size, tip, r * 0.6, true, &mut shape.strokes);
            }
        }
        Heads::Triangle => {
            let (a, b) = (tip - turn(25.0) * size, tip - turn(-25.0) * size);
            shape.ink.push(vec![tip, a, b]);
            for (p, q) in [(tip, a), (a, b), (b, tip)] {
                rough_line(rng, p, q, r * 0.4, false, &mut shape.strokes);
            }
        }
        Heads::Dot => {
            let radius = size * 0.28 + el.stroke_width * 0.5;
            shape.ink.push(
                (0..20)
                    .map(|i| {
                        let th = std::f32::consts::TAU * i as f32 / 20.0;
                        tip + Vector2::new(th.cos(), th.sin()) * radius
                    })
                    .collect(),
            );
        }
        Heads::Bar => {
            let across = Vector2::new(-d.y, d.x) * (size * 0.55);
            rough_line(rng, tip - across, tip + across, r * 0.6, true, &mut shape.strokes);
        }
        Heads::None => {}
    }
}

/// A pencil stroke as a tapering line: smoothed, thinner towards its ends
/// and where it was drawn fast (its points further apart), its half-width
/// at each point of its centre line.
fn brush(el: &Element) -> Vec<(Vector2, f32)> {
    let centre = smooth(&el.points);
    let half = outline_weight(el) * 0.5;
    if centre.len() < 2 {
        return centre.into_iter().map(|p| (p, half)).collect();
    }
    let mut along = vec![0.0f32];
    for w in centre.windows(2) {
        along.push(along.last().unwrap() + w[0].distance_to(w[1]));
    }
    let total = *along.last().unwrap();
    // The spacing of the points as drawn, against its median: speed.
    let mut gaps: Vec<f32> = el.points.windows(2).map(|w| w[0].distance_to(w[1])).collect();
    let raw = gaps.clone();
    gaps.sort_by(f32::total_cmp);
    let median = gaps.get(gaps.len() / 2).copied().unwrap_or(1.0).max(1e-3);
    let taper = (total * 0.18).clamp(4.0, 40.0);
    let ease = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut out: Vec<(Vector2, f32)> = centre
        .iter()
        .zip(&along)
        .enumerate()
        .map(|(i, (&p, &s))| {
            let ends = 0.3 + 0.7 * ease(s.min(total - s) / taper);
            let raw_i = (i * raw.len().max(1) / centre.len()).min(raw.len().saturating_sub(1));
            let speed = raw.get(raw_i).map_or(1.0, |g| g / median);
            let pace = (1.12 - 0.12 * (speed - 1.0)).clamp(0.78, 1.12);
            (p, half * ends * pace)
        })
        .collect();
    // Eased into each other, so the width does not jitter point to point.
    for _ in 0..2 {
        let r: Vec<f32> = out.iter().map(|o| o.1).collect();
        for i in 1..out.len() - 1 {
            out[i].1 = (r[i - 1] + 2.0 * r[i] + r[i + 1]) * 0.25;
        }
    }
    out
}

fn build_shape(el: &Element) -> Shape {
    let mut rng = Rng::new(el.seed);
    let r = el.roughness;
    let mut shape = Shape {
        fills: Vec::new(),
        hatch: Vec::new(),
        hatch_weight: if el.fill == Fill::Dots { el.stroke_width * 1.5 + 1.0 } else { el.stroke_width * 0.5 },
        strokes: Vec::new(),
        ink: Vec::new(),
        brush: Vec::new(),
        lo: Vector2::new(0.0, 0.0),
        hi: Vector2::new(0.0, 0.0),
    };
    let (w, h) = (el.w, el.h);
    let outline: Vec<Vector2> = match el.kind {
        Kind::Rectangle => vec![
            Vector2::new(0.0, 0.0),
            Vector2::new(w, 0.0),
            Vector2::new(w, h),
            Vector2::new(0.0, h),
        ],
        Kind::Diamond => vec![
            Vector2::new(w * 0.5, 0.0),
            Vector2::new(w, h * 0.5),
            Vector2::new(w * 0.5, h),
            Vector2::new(0.0, h * 0.5),
        ],
        Kind::Ellipse => (0..48)
            .map(|i| {
                let th = std::f32::consts::TAU * i as f32 / 48.0;
                Vector2::new(w * 0.5 * (1.0 + th.cos()), h * 0.5 * (1.0 + th.sin()))
            })
            .collect(),
        _ => Vec::new(),
    };
    if el.kind.is_box() {
        if el.background.is_some() {
            match el.fill {
                Fill::Solid => shape.fills.push(outline.clone()),
                fill => {
                    let gap = (el.stroke_width * 4.0).max(6.0);
                    fill_pattern(&mut rng, &outline, fill, gap, r, &mut shape.hatch);
                }
            }
        }
        if el.kind == Kind::Ellipse {
            let c = Vector2::new(w * 0.5, h * 0.5);
            rough_ellipse(&mut rng, c, w * 0.5, h * 0.5, r, &mut shape.strokes);
        } else {
            for i in 0..4 {
                rough_line(&mut rng, outline[i], outline[(i + 1) % 4], r, true, &mut shape.strokes);
            }
        }
    }
    match el.kind {
        Kind::Line | Kind::Arrow => {
            if el.points.len() > 2 && !el.elbow {
                rough_curve(&mut rng, &el.points, r, &mut shape.strokes);
            } else {
                for seg in el.points.windows(2) {
                    rough_line(&mut rng, seg[0], seg[1], r, true, &mut shape.strokes);
                }
            }
            let curve = path_curve(el);
            if matches!(el.heads, Heads::Arrow | Heads::Triangle | Heads::Dot | Heads::Bar | Heads::Both) {
                head(&mut rng, el, &curve, true, &mut shape);
            }
            if el.heads == Heads::Both {
                head(&mut rng, el, &curve, false, &mut shape);
            }
        }
        Kind::Freedraw => shape.brush = brush(el),
        _ => {}
    }
    // Turned about the middle of its box.
    if el.angle != 0.0 && !el.kind.is_path() {
        let c = Vector2::new(el.w * 0.5, el.h * 0.5);
        for line in shape.fills.iter_mut().chain(&mut shape.hatch).chain(&mut shape.strokes).chain(&mut shape.ink) {
            for p in line.iter_mut() {
                *p = c + turn(*p - c, el.angle);
            }
        }
    }
    let (mut lo, mut hi) = (Vector2::new(f32::MAX, f32::MAX), Vector2::new(f32::MIN, f32::MIN));
    for p in shape.fills.iter().chain(&shape.hatch).chain(&shape.strokes).chain(&shape.ink).flatten() {
        lo = Vector2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vector2::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    for &(p, r) in &shape.brush {
        lo = Vector2::new(lo.x.min(p.x - r), lo.y.min(p.y - r));
        hi = Vector2::new(hi.x.max(p.x + r), hi.y.max(p.y + r));
    }
    if lo.x <= hi.x {
        (shape.lo, shape.hi) = (lo, hi);
    }
    shape
}

fn color(hex: u32) -> Color {
    Color::from_hex(hex)
}

/// The weight an element's outline is drawn at, in board units.
fn outline_weight(el: &Element) -> f32 {
    if el.kind == Kind::Freedraw {
        el.stroke_width * 1.6
    } else {
        el.stroke_width
    }
}

/// Paint `shape` with its local origin at `origin` (overlay pixels), `scale`
/// pixels to the board unit, in the dark theme's colours if `dark`.
fn paint_shape(ov: &mut Overlay, el: &Element, shape: &Shape, origin: Vector2, scale: f32, dark: bool) {
    let map = |line: &[Vector2]| -> Vec<Vector2> { line.iter().map(|&p| origin + p * scale).collect() };
    if let Some(bg) = el.background {
        ov.no_stroke();
        ov.fill(color(themed(bg, dark)));
        for poly in &shape.fills {
            ov.polygon(&map(poly));
        }
        ov.no_fill();
        ov.stroke(color(themed(bg, dark)));
        ov.stroke_weight((shape.hatch_weight * scale).max(0.75));
        for line in &shape.hatch {
            ov.polyline(&map(line));
        }
    }
    let ink = color(themed(el.stroke, dark));
    if !shape.ink.is_empty() {
        ov.no_stroke();
        ov.fill(ink);
        for poly in &shape.ink {
            ov.polygon(&map(poly));
        }
    }
    ov.no_fill();
    ov.stroke(ink);
    ov.stroke_weight((outline_weight(el) * scale).max(0.75));
    for line in &shape.strokes {
        ov.polyline(&map(line));
    }
    // A pencil stroke: each stretch a capsule tapering from one width to
    // the next, so the line thins and thickens smoothly.
    for w in shape.brush.windows(2) {
        let (a, b) = (origin + w[0].0 * scale, origin + w[1].0 * scale);
        let (ra, rb) = ((w[0].1 * scale).max(0.4), (w[1].1 * scale).max(0.4));
        let r = ra.max(rb) + 1.0;
        ov.stroke_field_with_width(a.x.min(b.x) - r, a.y.min(b.y) - r, a.x.max(b.x) + r, a.y.max(b.y) + r, |p| {
            let (d, radius) = threers::sdf::d2::tapered_capsule_radius(p, a, b, ra, rb);
            (d + radius, radius)
        });
    }
    if let [(p, r)] = shape.brush[..] {
        let p = origin + p * scale;
        ov.no_stroke();
        ov.fill(ink);
        ov.circle(p.x, p.y, (r * scale).max(0.5));
    }
}

/// The patch of paper an arrow's or line's label sits on, so the line does
/// not run through it: `[x, y, w, h]` from the text's top-left `origin`, at
/// `scale`.
fn label_patch(el: &Element, origin: Vector2, scale: f32) -> [f32; 4] {
    let pad = 4.0 * scale;
    [origin.x - pad, origin.y - pad * 0.5, el.w * scale + 2.0 * pad, el.h * scale + pad]
}

/// Text with its top-left at `origin`.
/// `el` drawn with its top-left at `origin`, its baseline `baseline` of its
/// size below each line's top (its font's: see [`baseline_for`]).
fn paint_text(ov: &mut Overlay, el: &Element, origin: Vector2, scale: f32, dark: bool, baseline: f32) {
    let ink = color(themed(el.stroke, dark));
    let size = el.font_size * scale;
    text_font(ov, el, size);
    for (i, line) in el.text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let w = ov.measure_line(line).0;
        let x = origin.x + (el.w * scale - w).max(0.0) * el.align.share();
        let y = origin.y + i as f32 * el.font_size * LINE * scale;
        ov.no_stroke();
        ov.fill(ink);
        ov.text(x, y, line);
        if el.underline {
            let under = y + size * (baseline + 0.09);
            ov.no_fill();
            ov.stroke(ink);
            ov.stroke_weight((size * 0.06).max(1.0));
            ov.line(x, under, x + w, under);
        }
    }
    plain_font(ov);
}

/// Set the overlay's type for `el` at `size` pixels: its weight and slant.
fn text_font(ov: &mut Overlay, el: &Element, size: f32) {
    ov.text_size(size);
    ov.text_weight(if el.bold { 700 } else { 400 });
    ov.text_italic(el.italic);
}

/// Each line of a text and where it starts across its box, in board units,
/// as `paint_text` sets it (for the exports).
fn text_lines<'a>(measure: &mut Overlay, el: &'a Element) -> Vec<(usize, &'a str, f32, f32)> {
    text_font(measure, el, el.font_size);
    let out = el
        .text
        .split('\n')
        .enumerate()
        .filter(|(_, l)| !l.is_empty())
        .map(|(i, line)| {
            let w = measure.measure_line(line).0;
            (i, line, (el.w - w).max(0.0) * el.align.share(), w)
        })
        .collect();
    plain_font(measure);
    out
}

/// The overlay's type back to upright and regular.
fn plain_font(ov: &mut Overlay) {
    ov.text_weight(400);
    ov.text_italic(false);
}

// ---------------------------------------------------------------------------
// Geometry for hit tests and bindings

fn segment_distance(p: Vector2, a: Vector2, b: Vector2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-12)).clamp(0.0, 1.0);
    p.distance_to(a + ab * t)
}

/// Signed distance from `p` to a box element's or a text's outline,
/// negative inside.
fn outline_distance(el: &Element, p: Vector2) -> f32 {
    // (in its own frame: turning keeps distances)
    let p = el.to_local(p);
    let c = Vector2::new(el.x + el.w * 0.5, el.y + el.h * 0.5);
    let (hw, hh) = ((el.w * 0.5).max(1e-3), (el.h * 0.5).max(1e-3));
    let d = p - c;
    match el.kind {
        Kind::Ellipse => {
            let (nx, ny) = (d.x / hw, d.y / hh);
            ((nx * nx + ny * ny).sqrt() - 1.0) * hw.min(hh)
        }
        Kind::Diamond => {
            let corners = [
                Vector2::new(0.0, -hh),
                Vector2::new(hw, 0.0),
                Vector2::new(0.0, hh),
                Vector2::new(-hw, 0.0),
            ];
            let edge = (0..4)
                .map(|i| segment_distance(d, corners[i], corners[(i + 1) % 4]))
                .fold(f32::MAX, f32::min);
            if d.x.abs() / hw + d.y.abs() / hh <= 1.0 {
                -edge
            } else {
                edge
            }
        }
        _ => {
            let q = Vector2::new(d.x.abs() - hw, d.y.abs() - hh);
            Vector2::new(q.x.max(0.0), q.y.max(0.0)).length() + q.x.max(q.y).min(0.0)
        }
    }
}

/// Where the ray from a shape's centre towards `toward` leaves its outline,
/// `GAP` further on.
fn boundary_point(el: &Element, toward: Vector2) -> Vector2 {
    if el.angle != 0.0 {
        // In its own frame, then turned back.
        let mut flat = el.clone();
        flat.angle = 0.0;
        return el.to_world(boundary_point(&flat, el.to_local(toward)));
    }
    let c = el.center();
    let v = toward - c;
    let len = v.length();
    if len < 1e-4 {
        return c;
    }
    let d = v * (1.0 / len);
    let (hw, hh) = ((el.w * 0.5).max(1e-3), (el.h * 0.5).max(1e-3));
    let t = match el.kind {
        Kind::Ellipse => 1.0 / ((d.x / hw).powi(2) + (d.y / hh).powi(2)).sqrt(),
        Kind::Diamond => 1.0 / (d.x.abs() / hw + d.y.abs() / hh),
        _ => (hw / d.x.abs().max(1e-6)).min(hh / d.y.abs().max(1e-6)),
    };
    c + d * (t + GAP)
}

// ---------------------------------------------------------------------------
// Files

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn opt_id(v: Option<u64>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

/// One line per element, tab-separated. Rust prints an `f32` as the shortest
/// text that reads back to the same bits, so a save and load is exact.
fn save_text(elements: &[Element]) -> String {
    let mut out = String::from("threers-board 1\n");
    for e in elements.iter().filter(|e| !e.deleted) {
        let points: Vec<String> = e.points.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
        out += &format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{:06x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            e.id,
            e.kind.name(),
            e.x,
            e.y,
            e.w,
            e.h,
            e.stroke,
            e.background.map_or("-".into(), |b| format!("{b:06x}")),
            e.fill.name(),
            e.stroke_width,
            e.roughness,
            e.seed,
            e.version,
            opt_id(e.start_bind),
            opt_id(e.end_bind),
            opt_id(e.container),
            e.font_size,
            points.join(";"),
            escape(&e.text),
            e.heads.name(),
            if e.elbow { "elbow" } else { "free" },
            anchor_text(e.start_anchor),
            anchor_text(e.end_anchor),
            format_text(e),
            e.angle,
            e.image.as_ref().map_or("-".into(), |i| base64(&i.bytes)),
            opt_id(e.group),
            match (e.hidden, e.locked) {
                (false, false) => "-",
                (true, false) => "h",
                (false, true) => "l",
                (true, true) => "hl",
            },
        );
    }
    out
}

/// A text's formatting as its column has it: its emphases and alignment,
/// comma-separated (`bold,underline,center`).
fn format_text(e: &Element) -> String {
    let mut parts: Vec<&str> = TEXT_FLAGS
        .into_iter()
        .filter(|&f| e.flag(f))
        .map(|f| match f {
            TextFlag::Bold => "bold",
            TextFlag::Italic => "italic",
            TextFlag::Underline => "underline",
        })
        .collect();
    parts.push(e.align.name());
    let family = e.family.name();
    if e.family != Family::Sans {
        parts.push(&family);
    }
    parts.join(",")
}

fn parse_format(e: &mut Element, s: &str) -> Result<(), String> {
    for part in s.split(',').filter(|p| !p.is_empty() && *p != "-") {
        match part {
            "bold" => e.bold = true,
            "italic" => e.italic = true,
            "underline" => e.underline = true,
            "left" => e.align = Align::Left,
            "center" => e.align = Align::Center,
            "right" => e.align = Align::Right,
            f if Family::parse(f).is_some() => e.family = Family::parse(f).unwrap(),
            _ => return Err(format!("text format {part:?}")),
        }
    }
    Ok(())
}

fn anchor_text(anchor: Option<[f32; 2]>) -> String {
    anchor.map_or("-".into(), |[x, y]| format!("{x},{y}"))
}

fn parse_anchor(s: Option<&str>) -> Result<Option<[f32; 2]>, String> {
    let Some(s) = s.filter(|s| *s != "-") else { return Ok(None) };
    let (x, y) = s.split_once(',').ok_or(format!("anchor {s:?}"))?;
    let f = |v: &str| v.parse::<f32>().map_err(|e| format!("anchor {s:?}: {e}"));
    Ok(Some([f(x)?, f(y)?]))
}

fn load_text(text: &str) -> Result<Vec<Element>, String> {
    let mut lines = text.lines();
    if lines.next() != Some("threers-board 1") {
        return Err("not a threers board".into());
    }
    let f = |s: &str| s.parse::<f32>().map_err(|e| format!("{s:?}: {e}"));
    let id = |s: &str| -> Result<Option<u64>, String> {
        if s == "-" {
            Ok(None)
        } else {
            s.parse().map(Some).map_err(|e| format!("{s:?}: {e}"))
        }
    };
    let hex = |s: &str| u32::from_str_radix(s, 16).map_err(|e| format!("{s:?}: {e}"));
    let mut out = Vec::new();
    for (n, line) in lines.enumerate().filter(|(_, l)| !l.is_empty()) {
        let c: Vec<&str> = line.split('\t').collect();
        // (a 20th, the heads, and a 21st, the routing, since they came; a
        // file without them has the defaults)
        // (and the 22nd and 23rd, the ends' anchors, the 24th, a text's
        // formatting, the 25th, its turn, the 26th, a picture's file, and
        // the 27th, its group, and the 28th, hidden or locked)
        if !(19..=28).contains(&c.len()) {
            return Err(format!("line {}: {} fields, not 28", n + 2, c.len()));
        }
        let mut points = Vec::new();
        for pair in c[17].split(';').filter(|s| !s.is_empty()) {
            let (x, y) = pair.split_once(',').ok_or(format!("point {pair:?}"))?;
            points.push(Vector2::new(f(x)?, f(y)?));
        }
        let kind = Kind::parse(c[1]).ok_or(format!("kind {:?}", c[1]))?;
        if kind.is_path() && points.len() < 2 {
            return Err(format!("line {}: a {} needs two points", n + 2, c[1]));
        }
        out.push(Element {
            id: c[0].parse().map_err(|e| format!("id: {e}"))?,
            kind,
            x: f(c[2])?,
            y: f(c[3])?,
            w: f(c[4])?,
            h: f(c[5])?,
            stroke: hex(c[6])?,
            background: if c[7] == "-" { None } else { Some(hex(c[7])?) },
            fill: Fill::parse(c[8]).ok_or(format!("fill {:?}", c[8]))?,
            stroke_width: f(c[9])?,
            roughness: f(c[10])?,
            seed: c[11].parse().map_err(|e| format!("seed: {e}"))?,
            version: c[12].parse().map_err(|e| format!("version: {e}"))?,
            deleted: false,
            start_bind: id(c[13])?,
            end_bind: id(c[14])?,
            container: id(c[15])?,
            font_size: f(c[16])?,
            points,
            text: unescape(c[18]),
            heads: match c.get(19) {
                Some(h) => Heads::parse(h).ok_or(format!("heads {h:?}"))?,
                None => Heads::of(kind),
            },
            elbow: match c.get(20).copied() {
                None | Some("free") => false,
                Some("elbow") => true,
                Some(r) => return Err(format!("routing {r:?}")),
            },
            start_anchor: parse_anchor(c.get(21).copied())?,
            end_anchor: parse_anchor(c.get(22).copied())?,
            bold: false,
            italic: false,
            underline: false,
            align: if id(c[15])?.is_some() { Align::Center } else { Align::Left },
            family: Family::Sans,
            angle: match c.get(24) {
                Some(a) => f(a)?,
                None => 0.0,
            },
            image: match c.get(25).copied() {
                None | Some("-") => None,
                Some(b) => Some(ImageRef::new(&unbase64(b).ok_or(format!("line {}: a picture's file", n + 2))?)),
            },
            group: match c.get(26) {
                Some(g) => id(g)?,
                None => None,
            },
            hidden: c.get(27).is_some_and(|f| f.contains('h')),
            locked: c.get(27).is_some_and(|f| f.contains('l')),
        });
        if let Some(format) = c.get(23) {
            parse_format(out.last_mut().unwrap(), format)?;
        }
    }
    Ok(out)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// `png` with an uncompressed `iTXt` chunk (UTF-8, unlike `tEXt`) after its
/// header.
fn png_with_text(png: &[u8], key: &str, text: &str) -> Vec<u8> {
    let mut chunk = b"iTXt".to_vec();
    chunk.extend_from_slice(key.as_bytes());
    // keyword terminator, not compressed, method, empty language and translation
    chunk.extend_from_slice(&[0, 0, 0, 0, 0]);
    chunk.extend_from_slice(text.as_bytes());
    let ihdr_end = 8 + 8 + 13 + 4;
    let mut out = png[..ihdr_end].to_vec();
    out.extend_from_slice(&((chunk.len() - 4) as u32).to_be_bytes());
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    out.extend_from_slice(&png[ihdr_end..]);
    out
}

/// The text of the `iTXt` chunk under `key`, if the PNG has one.
fn png_text(png: &[u8], key: &str) -> Option<String> {
    let mut at = 8;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().ok()?) as usize;
        let kind = &png[at + 4..at + 8];
        let data = png.get(at + 8..at + 8 + len)?;
        if kind == b"iTXt" && data.starts_with(key.as_bytes()) && data.get(key.len()) == Some(&0) {
            let rest = &data[key.len() + 1..];
            // compression flag and method, then two NUL-terminated strings
            if rest.first() != Some(&0) {
                return None;
            }
            let mut fields = rest[2..].splitn(3, |&b| b == 0);
            let (_lang, _translated, body) = (fields.next()?, fields.next()?, fields.next()?);
            return String::from_utf8(body.to_vec()).ok();
        }
        at += 12 + len;
    }
    None
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A CSS family list with the CJK fonts `text_needs`, of those `cjk`
/// carried, before its generic family: CJK characters fall back to them.
fn css_with_cjk(css: &str, cjk: &[Cjk], text_needs: &[Cjk]) -> String {
    let names: Vec<&str> = cjk.iter().filter(|c| text_needs.contains(c)).map(|c| c.family()).collect();
    if names.is_empty() {
        return css.to_string();
    }
    match css.rsplit_once(',') {
        Some((named, generic)) => format!("{named}, {}, {}", names.join(", "), generic.trim()),
        None => format!("{css}, {}", names.join(", ")),
    }
}

/// How many colour components a JPEG has (1 grey, 3 colour, 4 CMYK), from
/// its frame header.
fn jpeg_components(bytes: &[u8]) -> Option<u8> {
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xff {
            return None;
        }
        let marker = bytes[at + 1];
        let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return bytes.get(at + 9).copied();
        }
        at += 2 + len;
    }
    None
}

fn unbase64(s: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// A PDF literal string's inside, in WinAnsi: Latin-1 as it is, other
/// characters as `?` (the standard fonts have no more).
fn pdf_string(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => match winansi(c) {
                Some(code) => out += &format!("\\{code:03o}"),
                None => out.push('?'),
            },
        }
    }
    out
}

/// WinAnsi's codes from 128 (Windows-1252's): `None` where it has none.
const WINANSI_HIGH: [Option<char>; 32] = [
    Some('€'), None, Some('‚'), Some('ƒ'), Some('„'), Some('…'), Some('†'), Some('‡'),
    Some('ˆ'), Some('‰'), Some('Š'), Some('‹'), Some('Œ'), None, Some('Ž'), None,
    None, Some('‘'), Some('’'), Some('“'), Some('”'), Some('•'), Some('–'), Some('—'),
    Some('˜'), Some('™'), Some('š'), Some('›'), Some('œ'), None, Some('ž'), Some('Ÿ'),
];

/// A character's code in WinAnsi, beyond ASCII: Latin-1 from 160, and
/// Windows-1252's dashes, quotes and the rest from 128.
fn winansi(c: char) -> Option<u32> {
    match c {
        '\u{a0}'..='\u{ff}' => Some(c as u32),
        _ => WINANSI_HIGH.iter().position(|&h| h == Some(c)).map(|i| 128 + i as u32),
    }
}

/// The character WinAnsi code `code` stands for.
fn winansi_char(code: u32) -> Option<char> {
    match code {
        128..=159 => WINANSI_HIGH[(code - 128) as usize],
        _ => char::from_u32(code),
    }
}

/// The board an exported SVG carries in its metadata.
fn svg_board(svg: &str) -> Option<String> {
    let open = format!("<metadata id=\"{PNG_KEY}\">");
    let start = svg.find(&open)? + open.len();
    let end = start + svg[start..].find("</metadata>")?;
    Some(xml_unescape(&svg[start..end]))
}

/// The board an exported PDF carries in its comments.
fn pdf_board(pdf: &[u8]) -> Option<String> {
    let mark = format!("%{PNG_KEY} ");
    let text: Vec<&str> = pdf
        .split(|&b| b == b'\n')
        .filter_map(|line| line.strip_prefix(mark.as_bytes()))
        .map(std::str::from_utf8)
        .collect::<Result<_, _>>()
        .ok()?;
    (!text.is_empty()).then(|| text.join("\n") + "\n")
}

/// A board file's elements, or an exported PNG's, SVG's or PDF's.
fn load_bytes(name: &str, bytes: &[u8]) -> Result<Vec<Element>, String> {
    let lower = name.to_lowercase();
    let text = if bytes.starts_with(b"\x89PNG") || lower.ends_with(".png") {
        png_text(bytes, PNG_KEY).ok_or("this PNG carries no board")?
    } else if bytes.starts_with(b"%PDF") || lower.ends_with(".pdf") {
        pdf_board(bytes).ok_or("this PDF carries no board")?
    } else if lower.ends_with(".svg") || bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") {
        svg_board(&String::from_utf8_lossy(bytes)).ok_or("this SVG carries no board")?
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?
    };
    load_text(&text)
}

// ---------------------------------------------------------------------------
// The app

#[derive(Clone, Copy)]
struct View {
    /// The board point at the window's top-left corner.
    scroll: Vector2,
    zoom: f32,
    /// Physical pixels per logical pixel.
    sf: f32,
}

impl View {
    fn scale(&self) -> f32 {
        self.zoom * self.sf
    }

    fn to_screen(self, p: Vector2) -> Vector2 {
        (p - self.scroll) * self.scale()
    }

    fn to_board(self, p: Vector2) -> Vector2 {
        self.scroll + p * (1.0 / self.scale())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    /// Top-left, top-right, bottom-right, bottom-left.
    Corner(usize),
    Start,
    End,
    /// An arrow's or line's bend: one of its points between its ends.
    Point(usize),
    /// The middle of an arrow's or line's `i`th stretch: dragged, it bends
    /// it there (a new point after the `i`th).
    Mid(usize),
    /// Above it: dragged round, it turns it.
    Rotate,
}

enum Drag {
    None,
    Create { id: u64, origin: Vector2 },
    Move { start: Vector2, originals: Vec<(u64, Vector2)> },
    Resize { handle: Handle, grab: Vector2, original: Box<Element> },
    Select { start: Vector2, now: Vector2, before: Vec<u64> },
    Pan { start: Vector2, scroll: Vector2 },
    /// A press or a finger in the text being typed.
    Text,
    /// Several things turned together about their middle: it, the pointer's
    /// angle from it when pressed, and the things as they were.
    Turn { center: Vector2, from: f32, originals: Vec<Element> },
    /// A row of the layers panel dragged: what it names, where it was
    /// pressed (down the screen), and the place in the list it would go
    /// (before that row; the list's length for the bottom) once it moves.
    Layer { id: u64, start: f32, to: Option<usize> },
}

/// Text being typed: threers-ui's own editing, on a text element.
struct Editing {
    id: u64,
    /// The text, its selection (in characters) and its undo, edited as
    /// threers-ui edits a field: the keyboard's shortcuts, words, lines and
    /// the clipboard.
    field: TextField,
    /// A finger on it, as iOS edits text: taps, handles and the edit menu.
    touch: TouchSelection,
}

impl Editing {
    /// `text` with the caret at its end, `sf` device pixels to the point.
    fn new(id: u64, text: &str, sf: f32) -> Editing {
        // iOS's gestures, measured in points.
        let mut config = TouchConfig::default();
        config.tap_slop *= sf;
        config.handle_reach *= sf;
        config.bar_reach *= sf;
        config.knob *= sf;
        // What a board can do: no looking up, translating or sharing.
        config.selection_actions = vec![EditAction::Cut, EditAction::Copy, EditAction::Paste, EditAction::SelectAll];
        config.caret_actions = vec![EditAction::Paste, EditAction::Select, EditAction::SelectAll];
        Editing { id, field: TextField::new(text), touch: TouchSelection::with_config(config) }
    }
}

/// Where a text element's characters are on screen, to find the character
/// under a point and the caret's box at a character.
struct TextLayout {
    /// The first line's top-left, and a line's height, in overlay pixels.
    origin: Vector2,
    line: f32,
    /// Each line's first character, and the x of every boundary between its
    /// characters from its start (one more than it has characters).
    lines: Vec<(usize, Vec<f32>)>,
}

impl TextLayout {
    fn index_at(&self, x: f32, y: f32) -> usize {
        let row = (((y - self.origin.y) / self.line).floor().max(0.0) as usize).min(self.lines.len() - 1);
        let (first, xs) = &self.lines[row];
        let x = x - self.origin.x;
        let nearest = (0..xs.len())
            .min_by(|&a, &b| (xs[a] - x).abs().total_cmp(&(xs[b] - x).abs()))
            .unwrap_or(0);
        first + nearest
    }

    fn row_of(&self, index: usize) -> usize {
        self.lines.iter().rposition(|(first, _)| *first <= index).unwrap_or(0)
    }

    fn caret(&self, index: usize) -> UiRect {
        let row = self.row_of(index);
        let (first, xs) = &self.lines[row];
        let col = (index - first).min(xs.len() - 1);
        UiRect {
            x: self.origin.x + xs[col],
            y: self.origin.y + row as f32 * self.line,
            width: 1.0,
            height: self.line,
        }
    }

    /// The boxes a selection `lo..hi` covers, a line at a time.
    fn selection(&self, lo: usize, hi: usize) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        for (row, (first, xs)) in self.lines.iter().enumerate() {
            let end = first + xs.len() - 1;
            let (a, b) = (lo.max(*first), hi.min(end));
            // a selection running on past the line takes its newline too
            let past = hi > end && lo <= end;
            if a > b || (a == b && !past) {
                continue;
            }
            let (x0, x1) = (xs[a - first], xs[b - first] + if past { self.line * 0.25 } else { 0.0 });
            let y = self.origin.y + row as f32 * self.line;
            out.push([self.origin.x + x0, y, self.origin.x + x1, y + self.line]);
        }
        out
    }
}

/// The edit menu's choices this board offers.
const EDIT_ACTIONS: [EditAction; 5] =
    [EditAction::Cut, EditAction::Copy, EditAction::Paste, EditAction::Select, EditAction::SelectAll];

/// An element painted once at one zoom.
struct Raster {
    key: u64,
    scale: f32,
    /// Painted in the dark theme's colours.
    dark: bool,
    /// Where the canvas's top-left is, in the element's own coordinates.
    lo: Vector2,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Light or dark, or as the system is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Theme {
    System,
    Light,
    Dark,
}

// `name` and `parse` are for a page keeping the theme.
#[allow(dead_code)]
impl Theme {
    const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    fn name(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    fn parse(s: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.name() == s)
    }

    fn label(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// The interface's colours in one theme.
struct Palette {
    paper: u32,
    panel: u32,
    border: u32,
    shadow: f32,
    label: u32,
    ink: u32,
    hint: u32,
    hover: u32,
    active: u32,
    swatch_border: u32,
    disabled: u32,
    number: u32,
    message: u32,
}

const LIGHT: Palette = Palette {
    paper: PAPER,
    panel: 0xffffff,
    border: 0xe4e4e0,
    shadow: 0.12,
    label: 0x6b6b6b,
    ink: 0x3a3a3a,
    hint: 0x8a8a8a,
    hover: 0xf0f0ee,
    active: 0xdde8fb,
    swatch_border: 0xdcdcd8,
    disabled: 0xc4c4c0,
    number: 0x9a9a9a,
    message: 0x2f9e44,
};

const DARK: Palette = Palette {
    paper: 0x121214,
    panel: 0x232329,
    border: 0x34343c,
    shadow: 0.4,
    label: 0xa0a0a8,
    ink: 0xe2e2e8,
    hint: 0x7c7c86,
    hover: 0x303038,
    active: 0x2b3d5e,
    swatch_border: 0x40404a,
    disabled: 0x56565e,
    number: 0x76767e,
    message: 0x69db7c,
};

/// A board colour as the dark theme shows it: its lightness turned over and
/// its hue kept, so dark ink reads light, a pastel fill goes deep, and red
/// stays red. The board keeps the colour as it was picked.
fn themed(hex: u32, dark: bool) -> u32 {
    if !dark {
        return hex;
    }
    let [r, g, b] = [16, 8, 0].map(|s| ((hex >> s) & 0xff) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) * 0.5;
    let d = max - min;
    // HSL: hue and saturation kept, lightness turned over (not quite to the
    // ends, so ink is not paper-white).
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let l = 0.07 + 0.86 * (1.0 - l);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let [r, g, b] = [r, g, b].map(|v| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u32);
    (r << 16) | (g << 8) | b
}

/// The buttons that are not tools or styles, and the menu's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Menu,
    Undo,
    Redo,
    Duplicate,
    Delete,
    /// Shows or hides the style panel, in the compact layout.
    Style,
    Open,
    Save,
    ExportPng,
    ExportSvg,
    ExportPdf,
    /// One of the menu's three theme buttons.
    Theme(Theme),
    /// Upload a font (a page's file picker).
    UploadFont,
    /// Put a picture on the board (likewise).
    InsertImage,
    /// What is selected made a group, or its groups undone.
    Group,
    Ungroup,
    /// Taps add to what is selected, or take from it (a finger's shift).
    Several,
    /// Everything selected.
    SelectAll,
    /// The layers panel, open or closed.
    Layers,
    /// What is selected over everything else, or under it.
    Front,
    Back,
    /// The selection to the clipboard, or from it.
    Copy,
    Cut,
    Paste,
    /// Which forms Chinese characters take: one of the menu's four.
    Han(Cjk),
    /// Snapping to the grid, shown; and to angles.
    Grid,
    Angles,
}

impl Command {
    /// A row in the menu, by its words.
    fn row(self) -> Option<&'static str> {
        Some(match self {
            Command::Open => "Open…",
            Command::Save => "Save board",
            Command::ExportPng => "Export PNG image",
            Command::ExportSvg => "Export SVG",
            Command::ExportPdf => "Export PDF",
            Command::UploadFont => "Upload font…",
            Command::InsertImage => "Insert image…",
            Command::SelectAll => "Select all",
            Command::Layers => "Layers",
            Command::Copy => "Copy",
            Command::Cut => "Cut",
            Command::Paste => "Paste",
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum UiAction {
    Tool(Tool),
    Command(Command),
    Stroke(u32),
    Background(Option<u32>),
    Fill(Fill),
    Width(f32),
    Rough(f32),
    Arrange(Arrange),
    /// A row of the layers panel: the thing it names.
    Layer(u64),
    /// A layer's eye and padlock.
    LayerHide(u64),
    LayerLock(u64),
    /// The layers panel's list paged back or on.
    LayersPage(bool),
    Heads(Heads),
    /// Arrows routed in right angles (`true`), or through their points.
    Elbow(bool),
    FontSize(f32),
    Family(Family),
    /// The Font row's "+": upload one.
    AddFont,
    /// Turns an emphasis on or off.
    Text(TextFlag),
    Align(Align),
}

struct UiItem {
    rect: [f32; 4],
    action: UiAction,
}

struct UiLayout {
    items: Vec<UiItem>,
    panels: Vec<[f32; 4]>,
    labels: Vec<(f32, f32, &'static str)>,
}

/// Whether `p` is in the box `[x0, y0, x1, y1]`.
fn inside_box(r: [f32; 4], p: Vector2) -> bool {
    p.x >= r[0] && p.y >= r[1] && p.x < r[2] && p.y < r[3]
}

fn inside(rect: [f32; 4], p: Vector2) -> bool {
    p.x >= rect[0] && p.y >= rect[1] && p.x < rect[0] + rect[2] && p.y < rect[1] + rect[3]
}

struct App {
    elements: Vec<Element>,
    next_id: u64,
    seeds: Rng,
    style: Style,
    tool: Tool,
    /// Top-level elements: never a shape's label, which goes with its shape.
    selected: Vec<u64>,
    view: View,
    size: (u32, u32),
    /// Overlay pixels.
    pointer: Vector2,
    drag: Drag,
    editing: Option<Editing>,
    undo: Vec<Vec<Element>>,
    redo: Vec<Vec<Element>>,
    /// The board as the last finished gesture left it.
    committed: Vec<Element>,
    shapes: HashMap<u64, (u64, Shape)>,
    rasters: HashMap<u64, Raster>,
    /// For measuring text without a frame.
    measure: Overlay,
    /// The board file's name; an export is named after it.
    name: String,
    /// Files saved or exported, for the host to write or offer for download.
    outbox: Vec<(String, Vec<u8>)>,
    /// A message and when it was said, in [`now`](Self::now)'s seconds.
    status: Option<(String, f32)>,
    /// Seconds, as the host counts them (no clock in a browser's wasm).
    now: f32,
    /// Bumped whenever the board changes, for a host that autosaves.
    generation: u64,
    centred: bool,
    /// The last press came from a finger: bigger targets, no hover.
    touch: bool,
    /// The host can offer a file to open (a page can, a window here not).
    can_open: bool,
    /// Open… was picked, for the host to show its file picker.
    open_requested: bool,
    /// Upload font… was picked, likewise.
    font_requested: bool,
    /// Insert image… was picked, likewise.
    image_requested: bool,
    /// Pictures' pixels, by their file's number: width, height, RGBA.
    pictures: HashMap<u64, std::sync::Arc<(u32, u32, Vec<u8>)>>,
    menu_open: bool,
    /// Taps add to the selection or take from it, as with shift (for a
    /// finger, which has none).
    several: bool,
    /// The layers panel: open, and the first of its rows shown.
    layers_open: bool,
    layers_from: usize,
    /// The style panel, in the compact layout (the wide one always has it).
    style_open: bool,
    theme: Theme,
    /// Snapping: positions to the grid (shown), turns and lines to angles.
    grid: bool,
    snap_angles: bool,
    /// Whether the system shows things dark, as the host last said.
    system_dark: bool,
    /// The board paints its own paper (a window can't change its
    /// background); a page sets its own instead.
    paints_paper: bool,
    /// Overlay pixels `[x0, y0, x1, y1]` the next [`draw_board`](Self::draw_board)
    /// is limited to (a host redrawing only what changed), as the overlay's
    /// window is.
    clip: Option<[f32; 4]>,
    /// Each family's pen: an overlay with its font set once, that its texts
    /// are measured with and drawn by (sans for a family not given yet).
    pens: HashMap<Family, Pen>,
    /// Bumped with each font given, so texts are drawn again in it.
    faces: u64,
    /// Each family's font as given, which its pen is made from again when
    /// the CJK fonts it falls back to change.
    masters: HashMap<Family, threers::captions::CaptionFont>,
    /// Katagami's CJK companions given, and their files for the exports.
    cjk: HashMap<Cjk, (threers::captions::CaptionFont, std::sync::Arc<[u8]>)>,
    /// Which forms Chinese characters take: which CJK font comes first.
    han: Cjk,
    /// The files of the fonts given as files (fetched, uploaded), where
    /// their licences let an export carry them.
    font_files: HashMap<Family, FontFiles>,
    /// Files of the standard PDF fonts (by number, 1 to 12) a host has —
    /// the system's Helvetica and Times — for a PDF to carry, so they draw
    /// the same in any reader, bold and italic included.
    standard_faces: HashMap<usize, std::sync::Arc<[u8]>>,
    /// Texts drawn once at one zoom, as shapes are.
    text_rasters: HashMap<u64, Raster>,
    pass: Pass,
    /// The host has a clipboard of its own (a page's is the browser's, read
    /// later): cut and copy go to `clipboard_out`, and paste asks with
    /// `paste_requested`, for it to [`paste`](Self::paste) back. Else they
    /// use threers-ui's clipboard for this thread.
    host_clipboard: bool,
    clipboard_out: Option<String>,
    paste_requested: bool,
    /// While a drag is on layers: what it lifts and what follows it live.
    layer: Option<(std::collections::HashSet<u64>, std::collections::HashSet<u64>)>,
}

impl App {
    fn new(name: &str, seed: u64) -> App {
        App {
            elements: Vec::new(),
            next_id: 1,
            seeds: Rng::new(seed),
            style: Style {
                stroke: INK,
                background: None,
                fill: Fill::Hachure,
                width: 2.0,
                roughness: 1.0,
                font_size: 20.0,
                heads: Heads::Arrow,
                elbow: false,
                bold: false,
                italic: false,
                underline: false,
                align: Align::Left,
                family: Family::Sans,
            },
            tool: Tool::Select,
            selected: Vec::new(),
            view: View {
                scroll: Vector2::new(0.0, 0.0),
                zoom: 1.0,
                sf: 1.0,
            },
            size: (960, 720),
            pointer: Vector2::new(0.0, 0.0),
            drag: Drag::None,
            editing: None,
            undo: Vec::new(),
            redo: Vec::new(),
            committed: Vec::new(),
            shapes: HashMap::new(),
            rasters: HashMap::new(),
            measure: Overlay::new(4, 4),
            name: name.to_string(),
            outbox: Vec::new(),
            status: None,
            now: 0.0,
            generation: 0,
            centred: false,
            touch: false,
            can_open: false,
            open_requested: false,
            font_requested: false,
            image_requested: false,
            pictures: HashMap::new(),
            menu_open: false,
            style_open: false,
            several: false,
            layers_open: false,
            layers_from: 0,
            theme: Theme::System,
            grid: false,
            snap_angles: false,
            system_dark: false,
            paints_paper: false,
            clip: None,
            pens: HashMap::new(),
            faces: 0,
            masters: HashMap::new(),
            cjk: HashMap::new(),
            han: Cjk::Sc,
            font_files: HashMap::new(),
            standard_faces: HashMap::new(),
            text_rasters: HashMap::new(),
            pass: Pass::All,
            host_clipboard: false,
            clipboard_out: None,
            paste_requested: false,
            layer: None,
        }
    }

    fn set_elements(&mut self, elements: Vec<Element>) {
        self.next_id = elements.iter().map(|e| e.id + 1).max().unwrap_or(1);
        self.elements = elements;
        self.selected.clear();
        self.layout();
        self.committed = self.elements.clone();
        self.undo.clear();
        self.redo.clear();
        self.generation += 1;
    }

    fn say(&mut self, message: String) {
        self.status = Some((message, self.now));
    }

    /// How long until the board looks different with no input: the caret's
    /// blink, a message going away.
    fn redraw_after(&self) -> Option<f32> {
        if let Some(edit) = &self.editing {
            return Some(if edit.touch.needs_frame() { 0.05 } else { 0.5 });
        }
        let (_, at) = self.status.as_ref()?;
        let left = 3.0 - (self.now - at);
        (left > 0.0).then_some(left + 0.05)
    }

    // -- the list ----------------------------------------------------------

    fn index(&self, id: u64) -> Option<usize> {
        self.elements.iter().position(|e| e.id == id && !e.deleted)
    }

    fn get(&self, id: u64) -> Option<&Element> {
        self.index(id).map(|i| &self.elements[i])
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Element> {
        self.index(id).map(|i| &mut self.elements[i])
    }

    fn label_of(&self, container: u64) -> Option<u64> {
        self.elements
            .iter()
            .find(|e| !e.deleted && e.container == Some(container))
            .map(|e| e.id)
    }

    fn new_element(&mut self, kind: Kind, at: Vector2) -> Element {
        let id = self.next_id;
        self.next_id += 1;
        Element {
            id,
            kind,
            x: at.x,
            y: at.y,
            w: 0.0,
            h: 0.0,
            points: if kind.is_path() {
                vec![Vector2::new(0.0, 0.0); if kind == Kind::Freedraw { 1 } else { 2 }]
            } else {
                Vec::new()
            },
            stroke: self.style.stroke,
            background: self.style.background,
            fill: self.style.fill,
            stroke_width: self.style.width,
            roughness: self.style.roughness,
            seed: self.seeds.next_u64(),
            version: 1,
            deleted: false,
            start_bind: None,
            end_bind: None,
            container: None,
            text: String::new(),
            font_size: self.style.font_size,
            heads: if kind == Kind::Arrow { self.style.heads } else { Heads::of(kind) },
            elbow: matches!(kind, Kind::Arrow | Kind::Line) && self.style.elbow,
            start_anchor: None,
            end_anchor: None,
            bold: self.style.bold,
            italic: self.style.italic,
            underline: self.style.underline,
            align: self.style.align,
            family: self.style.family,
            angle: 0.0,
            image: None,
            group: None,
            hidden: false,
            locked: false,
        }
    }

    fn add(&mut self, el: Element) -> u64 {
        let id = el.id;
        self.elements.push(el);
        id
    }

    /// The selection plus the labels that go with it, for operations on the
    /// list itself.
    fn selection_with_labels(&self) -> Vec<u64> {
        let mut ids = self.selected.clone();
        ids.extend(self.selected.iter().filter_map(|&id| self.label_of(id)));
        ids
    }

    // -- layout and history ------------------------------------------------

    /// Re-derive what follows from something else: text sizes, labels'
    /// positions, attached arrows' ends. Bumps the version of what moved.
    fn layout(&mut self) {
        let live = |els: &[Element], id: Option<u64>| {
            id.and_then(|id| els.iter().find(|e| e.id == id && !e.deleted).cloned())
        };
        for i in 0..self.elements.len() {
            if self.elements[i].deleted {
                continue;
            }
            let el = self.elements[i].clone();
            let mut next = el.clone();
            if el.kind == Kind::Text {
                let m = pen(&mut self.pens, el.family);
                text_font(m, &el, el.font_size);
                let lines: Vec<&str> = el.text.split('\n').collect();
                let w = lines
                    .iter()
                    .map(|l| if l.is_empty() { 0.0 } else { m.measure_line(l).0 })
                    .fold(0.0, f32::max);
                next.w = w.max(1.0);
                next.h = lines.len() as f32 * el.font_size * LINE;
                plain_font(m);
                match live(&self.elements, el.container) {
                    Some(c) => {
                        // A shape's middle, or halfway along an arrow or line.
                        let centre = if c.kind.is_path() { path_middle(&c) } else { c.center() };
                        next.x = centre.x - next.w * 0.5;
                        next.y = centre.y - next.h * 0.5;
                        // A shape's label turns with it.
                        next.angle = if c.kind.is_path() { 0.0 } else { c.angle };
                    }
                    None if el.container.is_some() => next.deleted = true,
                    None => {}
                }
            }
            if el.kind == Kind::Arrow {
                let (a, b) = (live(&self.elements, el.start_bind), live(&self.elements, el.end_bind));
                next.start_bind = a.as_ref().map(|e| e.id);
                next.end_bind = b.as_ref().map(|e| e.id);
                if el.start_bind.is_some() && el.start_bind == el.end_bind {
                    next.end_bind = None;
                }
                let (mut s, mut e) = (el.start(), el.end());
                let n = el.points.len();
                let bends: Vec<Vector2> = el.points[1..n - 1].iter().map(|&q| el.origin() + q).collect();
                // An end on a shape aims at the bend next to it, or else at
                // the other end (its shape's middle).
                let toward_start = bends.first().copied().unwrap_or_else(|| b.as_ref().map_or(e, |b| b.center()));
                let toward_end = bends.last().copied().unwrap_or_else(|| a.as_ref().map_or(s, |a| a.center()));
                // An anchor only holds while its end does.
                if next.start_bind.is_none() {
                    next.start_anchor = None;
                }
                if next.end_bind.is_none() {
                    next.end_anchor = None;
                }
                if let Some(a) = &a {
                    s = match next.start_anchor {
                        Some(anchor) => anchored(a, anchor).0,
                        None => boundary_point(a, toward_start),
                    };
                }
                if let Some(b) = &b.filter(|_| next.end_bind.is_some()) {
                    e = match next.end_anchor {
                        Some(anchor) => anchored(b, anchor).0,
                        None => boundary_point(b, toward_end),
                    };
                }
                next.x = s.x;
                next.y = s.y;
                next.points = std::iter::once(Vector2::new(0.0, 0.0))
                    // The bends stay where they are on the board, as the
                    // ends follow their shapes (and go with the arrow when
                    // it moves itself).
                    .chain(bends.iter().map(|&p| p - s))
                    .chain(std::iter::once(e - s))
                    .collect();
            }
            // An elbow: routed again from its ends, each on the side of its
            // shape that faces the other end.
            if el.elbow && matches!(el.kind, Kind::Arrow | Kind::Line) {
                let (a, b) = (live(&self.elements, next.start_bind), live(&self.elements, next.end_bind));
                let (s0, e0) = (el.start(), el.end());
                let toward_start = b.as_ref().map_or(e0, |b| b.center());
                let toward_end = a.as_ref().map_or(s0, |a| a.center());
                let (s, out_s) = match (&a, next.start_anchor) {
                    (Some(a), Some(anchor)) => {
                        let (at, out) = anchored(a, anchor);
                        (at, elbow_out(out, at, toward_start))
                    }
                    (Some(a), None) => {
                        let (at, out) = facing_side(a, toward_start);
                        (at, elbow_out(out, at, toward_start))
                    }
                    (None, _) => (s0, main_axis(toward_start - s0)),
                };
                let (e, out_e) = match (&b, next.end_anchor) {
                    (Some(b), Some(anchor)) => {
                        let (at, out) = anchored(b, anchor);
                        (at, elbow_out(out, at, toward_end))
                    }
                    (Some(b), None) => {
                        let (at, out) = facing_side(b, toward_end);
                        (at, elbow_out(out, at, toward_end))
                    }
                    (None, _) => (e0, main_axis(e0 - toward_end) * -1.0),
                };
                let boxes: Vec<(Vector2, Vector2)> = [&a, &b].into_iter().flatten().map(|x| x.bounds()).collect();
                let route = elbow_route(s, out_s, e, out_e, &boxes);
                next.x = s.x;
                next.y = s.y;
                next.points = route.into_iter().map(|p| p - s).collect();
            }
            if next != el {
                next.version += 1;
                self.elements[i] = next;
            }
        }
    }

    /// Close a gesture: one undo step, if it changed anything.
    fn commit(&mut self) {
        self.layout();
        if self.elements != self.committed {
            self.undo
                .push(std::mem::replace(&mut self.committed, self.elements.clone()));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.generation += 1;
        }
    }

    fn step_history(&mut self, back: bool) {
        self.finish_editing();
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(state) = from.pop() {
            to.push(std::mem::replace(&mut self.elements, state));
            self.committed = self.elements.clone();
            self.generation += 1;
            let live: Vec<u64> = self.selected.iter().copied().filter(|&id| self.get(id).is_some()).collect();
            self.selected = live;
        }
    }

    // -- hit testing -------------------------------------------------------

    fn tolerance(&self) -> f32 {
        (if self.touch { 12.0 } else { 6.0 }) / self.view.zoom
    }

    fn hits(&self, el: &Element, p: Vector2) -> bool {
        let tol = self.tolerance();
        match el.kind {
            k if k.is_box() => {
                let d = outline_distance(el, p);
                let solid = el.background.is_some() || self.label_of(el.id).is_some();
                if solid {
                    d < tol
                } else {
                    d.abs() < tol + el.stroke_width
                }
            }
            Kind::Text | Kind::Image => outline_distance(el, p) < tol,
            _ => {
                let o = el.origin();
                path_curve(el)
                    .windows(2)
                    .map(|w| segment_distance(p, o + w[0], o + w[1]))
                    .fold(f32::MAX, f32::min)
                    < tol + outline_weight(el)
            }
        }
    }

    /// The topmost element under `p`; a label answers for its shape.
    fn element_at(&self, p: Vector2) -> Option<u64> {
        for el in self.elements.iter().rev().filter(|e| !e.deleted && !e.hidden && !e.locked) {
            if let Some(c) = el.container {
                if outline_distance(el, p) < 0.0 {
                    return Some(c);
                }
            } else if self.hits(el, p) {
                return Some(el.id);
            }
        }
        None
    }

    /// The shape an arrow's end at `p` would attach to.
    fn bind_target(&self, p: Vector2, except: u64) -> Option<u64> {
        let reach = 10.0 / self.view.zoom;
        self.elements
            .iter()
            .rev()
            .filter(|e| !e.deleted && !e.hidden && e.id != except && e.container.is_none())
            .filter(|e| e.kind.is_box() || e.kind == Kind::Text || e.kind == Kind::Image)
            .find(|e| outline_distance(e, p) < reach)
            .map(|e| e.id)
    }

    /// The connector nearest `screen` within a snap's reach, on any shape
    /// but `except`: the shape and the anchor.
    fn connector_at(&self, screen: Vector2, except: u64) -> Option<(u64, [f32; 2])> {
        let reach = (if self.touch { 20.0 } else { 12.0 }) * self.view.sf;
        self.elements
            .iter()
            .filter(|e| self.connects(e, except))
            .flat_map(|e| connectors(e).into_iter().map(move |a| (e.id, a, connector_point(e, a))))
            .map(|(id, a, at)| (id, a, self.view.to_screen(at).distance_to(screen)))
            .filter(|&(.., d)| d < reach)
            .min_by(|x, y| x.2.total_cmp(&y.2))
            .map(|(id, a, _)| (id, a))
    }

    /// Whether an arrow (`arrow`) can be held to `e`'s connectors: shapes,
    /// texts and labels (a shape's, an arrow's), but not itself or its own
    /// label.
    fn connects(&self, e: &Element, arrow: u64) -> bool {
        !e.deleted
            && !e.hidden
            && e.id != arrow
            && (arrow == 0 || e.container != Some(arrow))
            && (e.kind.is_box() || e.kind == Kind::Image || (e.kind == Kind::Text && !e.text.is_empty()))
    }

    /// What an arrow end is aiming at, while one is: the arrow, which end
    /// (`true` for its end), and the shapes near the pointer, whose
    /// connectors show. With the arrow tool and nothing pressed, the start
    /// of one about to be drawn.
    fn connecting(&self) -> Option<(u64, bool, Vec<u64>)> {
        let (arrow, end) = match &self.drag {
            Drag::Create { id, .. } if self.get(*id).is_some_and(|e| e.kind == Kind::Arrow) => (*id, true),
            Drag::Resize { original, handle: h @ (Handle::Start | Handle::End), .. } if original.kind == Kind::Arrow => {
                (original.id, *h == Handle::End)
            }
            Drag::None if self.tool == Tool::Arrow && !self.touch => (0, false),
            _ => return None,
        };
        let near = 40.0 * self.view.sf;
        let shapes = self
            .elements
            .iter()
            .filter(|e| self.connects(e, arrow))
            .filter(|e| {
                let (lo, hi) = e.bounds();
                let (a, b) = (self.view.to_screen(lo), self.view.to_screen(hi));
                let p = self.pointer;
                p.x > a.x - near && p.y > a.y - near && p.x < b.x + near && p.y < b.y + near
            })
            .map(|e| e.id)
            .collect();
        Some((arrow, end, shapes))
    }

    /// Hold the arrow `id`'s end (or start) to the connector under
    /// `screen`, if there is one; else let it go free.
    fn snap_end(&mut self, id: u64, end: bool, screen: Vector2) {
        let snap = self.connector_at(screen, id);
        if let Some(el) = self.get_mut(id) {
            let (bind, anchor) = (snap.map(|s| s.0), snap.map(|s| s.1));
            if end {
                (el.end_bind, el.end_anchor) = (bind, anchor);
            } else {
                (el.start_bind, el.start_anchor) = (bind, anchor);
            }
        }
    }

    fn handles(&self, el: &Element) -> Vec<(Handle, Vector2)> {
        match el.kind {
            Kind::Arrow | Kind::Line => {
                let o = el.origin();
                let n = el.points.len();
                let mut out = vec![(Handle::Start, el.start()), (Handle::End, el.end())];
                // An elbow is routed, not bent.
                if el.elbow {
                    return out;
                }
                // A line, or an arrow free at both ends, turns (one held to
                // a shape follows it instead).
                if el.start_bind.is_none() && el.end_bind.is_none() {
                    let (lo, hi) = el.bounds();
                    out.push((Handle::Rotate, Vector2::new((lo.x + hi.x) * 0.5, lo.y - self.rotate_reach())));
                }
                out.extend((1..n - 1).map(|i| (Handle::Point(i), o + el.points[i])));
                // Each stretch's middle, on the curve: only on a stretch long
                // enough on screen that the line itself can still be taken
                // hold of (to move it) either side.
                let halves = catmull_rom(&el.points, 2);
                let room = 6.0 * self.mid_reach() / self.view.scale();
                out.extend(
                    (0..n - 1)
                        .filter(|&i| el.points[i].distance_to(el.points[i + 1]) > room)
                        .map(|i| (Handle::Mid(i), o + halves[2 * i + 1])),
                );
                out
            }
            // A label turns with its shape; free text by its own handle.
            Kind::Text if el.container.is_some() => Vec::new(),
            Kind::Text => {
                let top = el.to_world(Vector2::new(el.x + el.w * 0.5, el.y - self.rotate_reach()));
                vec![(Handle::Rotate, top)]
            }
            Kind::Freedraw => {
                let (lo, hi) = el.bounds();
                let pad = 4.0 / self.view.zoom;
                vec![
                    (Handle::Corner(0), Vector2::new(lo.x - pad, lo.y - pad)),
                    (Handle::Corner(1), Vector2::new(hi.x + pad, lo.y - pad)),
                    (Handle::Corner(2), Vector2::new(hi.x + pad, hi.y + pad)),
                    (Handle::Corner(3), Vector2::new(lo.x - pad, hi.y + pad)),
                    (Handle::Rotate, Vector2::new((lo.x + hi.x) * 0.5, lo.y - self.rotate_reach())),
                ]
            }
            _ => {
                // Its box's corners, turned as it is, and above its top.
                let pad = 4.0 / self.view.zoom;
                let (lo, hi) = (Vector2::new(el.x - pad, el.y - pad), Vector2::new(el.x + el.w + pad, el.y + el.h + pad));
                let corner = |x: f32, y: f32| el.to_world(Vector2::new(x, y));
                vec![
                    (Handle::Corner(0), corner(lo.x, lo.y)),
                    (Handle::Corner(1), corner(hi.x, lo.y)),
                    (Handle::Corner(2), corner(hi.x, hi.y)),
                    (Handle::Corner(3), corner(lo.x, hi.y)),
                    (Handle::Rotate, corner(el.x + el.w * 0.5, el.y - self.rotate_reach())),
                ]
            }
        }
    }

    /// The box round several things selected, and where its turning handle
    /// stands; `None` for one thing or none (which have their own handles).
    fn group_handle(&self) -> Option<((Vector2, Vector2), Vector2)> {
        if self.selected.len() < 2 {
            return None;
        }
        let boxes: Vec<(Vector2, Vector2)> = self.selected.iter().filter_map(|&id| self.get(id)).map(Element::bounds).collect();
        let lo = boxes.iter().fold(Vector2::new(f32::MAX, f32::MAX), |a, b| Vector2::new(a.x.min(b.0.x), a.y.min(b.0.y)));
        let hi = boxes.iter().fold(Vector2::new(f32::MIN, f32::MIN), |a, b| Vector2::new(a.x.max(b.1.x), a.y.max(b.1.y)));
        let pad = 8.0 / self.view.zoom;
        Some(((lo, hi), Vector2::new((lo.x + hi.x) * 0.5, lo.y - pad - self.rotate_reach())))
    }

    fn handle_at(&self, screen: Vector2) -> Option<(Handle, Vector2)> {
        if let Some((_, at)) = self.group_handle() {
            let near = self.view.to_screen(at).distance_to(screen) < self.handle_reach();
            return near.then_some((Handle::Rotate, at));
        }
        let [id] = self.selected[..] else { return None };
        let el = self.get(id)?;
        // The ends and bends first; a stretch's middle only right on it. And
        // a press on the line itself takes a handle only right on it too:
        // the line is there to be moved, and the reach a finger needs to take
        // a handle beside a thin line would cover most of a short curve.
        let on_line = el.kind.is_path() && self.hits(el, self.view.to_board(screen));
        let near = |&(h, at): &(Handle, Vector2)| {
            let reach = if matches!(h, Handle::Mid(_)) || on_line { self.mid_reach() } else { self.handle_reach() };
            self.view.to_screen(at).distance_to(screen) < reach
        };
        let handles = self.handles(el);
        let (mids, others): (Vec<_>, Vec<_>) = handles.into_iter().partition(|(h, _)| matches!(h, Handle::Mid(_)));
        others.into_iter().find(near).or_else(|| mids.into_iter().find(near))
    }

    /// `p` on the nearest grid point, where the grid is on.
    fn snap(&self, p: Vector2) -> Vector2 {
        if !self.grid {
            return p;
        }
        Vector2::new((p.x / GRID).round() * GRID, (p.y / GRID).round() * GRID)
    }

    /// How far above what is selected its turning handle stands, in board
    /// units (a set distance on screen).
    fn rotate_reach(&self) -> f32 {
        (if self.touch { 30.0 } else { 22.0 }) / self.view.zoom
    }

    /// How near a stretch's middle a press bends it, in overlay pixels.
    fn mid_reach(&self) -> f32 {
        (if self.touch { 11.0 } else { 6.0 }) * self.view.sf
    }

    /// How near a handle a press grabs it, in overlay pixels.
    fn handle_reach(&self) -> f32 {
        (if self.touch { 22.0 } else { 8.0 }) * self.view.sf
    }

    // -- input -------------------------------------------------------------

    fn event(&mut self, event: &Input) {
        match event {
            Input::Press { x, y, clicks, mods } => self.press(Vector2::new(*x, *y), *clicks, *mods),
            Input::Move { x, y } => self.drag_to(Vector2::new(*x, *y)),
            Input::Release { x, y } => self.release(Vector2::new(*x, *y)),
            Input::Key { key, text, mods } => self.key(key, text.as_deref(), *mods),
            Input::Wheel { dx, dy } => {
                let s = self.view.scale();
                self.view.scroll = self.view.scroll + Vector2::new(*dx, *dy) * (1.0 / s);
            }
            Input::Pinch { scale, x, y } => self.zoom_at(Vector2::new(*x, *y), *scale),
            Input::Cancel => self.cancel(),
        }
        self.layout();
    }

    fn zoom_at(&mut self, screen: Vector2, factor: f32) {
        let fixed = self.view.to_board(screen);
        self.view.zoom = (self.view.zoom * factor).clamp(0.1, 8.0);
        self.view.scroll = fixed - screen * (1.0 / self.view.scale());
    }

    /// Whether a press is dragging the view (the hand tool), for a host
    /// that would rather move it itself.
    // A page's; a window lets the board pan.
    #[allow(dead_code)]
    fn panning(&self) -> bool {
        matches!(self.drag, Drag::Pan { .. })
    }

    /// Whether a press is moving the selection.
    #[allow(dead_code)]
    fn moving(&self) -> bool {
        matches!(self.drag, Drag::Move { .. })
    }

    /// Split the board for a drag on layers: what moves rigidly with the
    /// selection (it, its labels, and arrows whose both ends go with it) is
    /// lifted; arrows held to it at one end only follow live.
    #[allow(dead_code)]
    fn lift(&mut self) {
        let mut lifted: std::collections::HashSet<u64> = self.selection_with_labels().into_iter().collect();
        let mut live = std::collections::HashSet::new();
        for el in self.elements.iter().filter(|e| !e.deleted && e.kind == Kind::Arrow) {
            let ends = [el.start_bind, el.end_bind];
            let held = |b: &Option<u64>| b.is_some_and(|b| lifted.contains(&b));
            let anchored = |b: &Option<u64>| b.is_some_and(|b| !lifted.contains(&b));
            if lifted.contains(&el.id) {
                // A selected arrow pinned to something staying put bends.
                if ends.iter().any(anchored) {
                    live.insert(el.id);
                }
            } else if ends.iter().any(held) && !ends.iter().all(held) {
                // One end follows, the other stays: it bends.
                live.insert(el.id);
            }
        }
        // Arrows tied at both ends to what moves move with it.
        for el in self.elements.iter().filter(|e| !e.deleted && e.kind == Kind::Arrow) {
            let held = |b: Option<u64>| b.is_some_and(|b| lifted.contains(&b));
            if held(el.start_bind) && held(el.end_bind) {
                live.remove(&el.id);
                lifted.insert(el.id);
            }
        }
        // An arrow's label moves as the arrow bends.
        let labels: Vec<u64> = live.iter().filter_map(|&id| self.label_of(id)).collect();
        live.extend(labels);
        for id in &live {
            lifted.remove(id);
        }
        self.layer = Some((lifted, live));
    }

    /// How far the lifted things have moved, in overlay pixels.
    #[allow(dead_code)]
    fn lift_offset(&self) -> Vector2 {
        let Drag::Move { originals, .. } = &self.drag else { return Vector2::new(0.0, 0.0) };
        let lifted = self.layer.as_ref().map(|(l, _)| l);
        originals
            .iter()
            .filter(|(id, _)| lifted.is_none_or(|l| l.contains(id)))
            .find_map(|&(id, o)| self.get(id).map(|e| (e.origin() - o) * self.view.scale()))
            .unwrap_or(Vector2::new(0.0, 0.0))
    }

    fn cancel(&mut self) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Create { .. } | Drag::Move { .. } | Drag::Resize { .. } | Drag::Turn { .. } => {
                self.elements = self.committed.clone();
                let live: Vec<u64> = self.selected.iter().copied().filter(|&id| self.get(id).is_some()).collect();
                self.selected = live;
            }
            Drag::Select { before, .. } => self.selected = before,
            Drag::Text => {
                self.drag_field(self.pointer, TouchPhase::Cancel);
            }
            Drag::Pan { .. } | Drag::Layer { .. } | Drag::None => {}
        }
    }

    fn press(&mut self, screen: Vector2, clicks: u32, mods: Mods) {
        self.pointer = screen;
        let p = self.view.to_board(screen);
        // The panels first: formatting the text being typed keeps it typed.
        let layout = self.ui_layout();
        if let Some(action) = layout.items.iter().find(|i| inside(i.rect, screen)).map(|i| i.action) {
            if self.editing.is_some() && !self.formats_text(action) {
                self.finish_editing();
            }
            if let UiAction::Layer(id) = action {
                self.pick_layer(id, mods.shift || self.several);
                self.drag = Drag::Layer { id, start: screen.y, to: None };
                return;
            }
            self.apply(action);
            return;
        }
        if self.editing.is_some() {
            if self.press_field(screen, clicks, mods) {
                return;
            }
            self.finish_editing();
        }
        if self.menu_open {
            // A press anywhere else only closes the menu.
            self.menu_open = false;
            return;
        }
        if layout.panels.iter().any(|&r| inside(r, screen)) {
            return;
        }
        match self.tool {
            Tool::Hand => {
                self.drag = Drag::Pan {
                    start: screen,
                    scroll: self.view.scroll,
                }
            }
            Tool::Select => self.press_select(screen, p, clicks, mods),
            Tool::Text => {
                self.tool = Tool::Select;
                self.start_text(p, None);
            }
            tool => {
                let kind = tool.creates().unwrap();
                // (from a grid point, but a pencil stroke from where it is)
                let p = if kind == Kind::Freedraw { p } else { self.snap(p) };
                let mut el = self.new_element(kind, p);
                if kind == Kind::Arrow {
                    // On a connector: held there. Else on a shape, wherever.
                    match self.connector_at(screen, 0) {
                        Some((id, anchor)) => (el.start_bind, el.start_anchor) = (Some(id), Some(anchor)),
                        None => el.start_bind = self.bind_target(p, 0),
                    }
                }
                if kind == Kind::Line || kind == Kind::Arrow || kind == Kind::Freedraw {
                    el.background = None;
                }
                let id = self.add(el);
                self.selected = vec![id];
                self.drag = Drag::Create { id, origin: p };
            }
        }
    }

    fn press_select(&mut self, screen: Vector2, p: Vector2, clicks: u32, mods: Mods) {
        // Two clicks on a bend take it out.
        if clicks >= 2
            && let Some((Handle::Point(i), _)) = self.handle_at(screen)
        {
            let id = self.selected[0];
            let el = self.get_mut(id).unwrap();
            el.points.remove(i);
            el.version += 1;
            self.commit();
            return;
        }
        if clicks >= 2 {
            match self.element_at(p).and_then(|id| self.get(id).cloned()) {
                Some(el) if el.kind == Kind::Text => self.editing = Some(Editing::new(el.id, &el.text, self.view.sf)),
                // Shapes, arrows and lines take labels.
                Some(el) if el.kind.is_box() || matches!(el.kind, Kind::Arrow | Kind::Line) => self.edit_label(el.id),
                Some(_) => {}
                None => self.start_text(p, None),
            }
            return;
        }
        if let Some((handle, at)) = self.handle_at(screen) {
            if self.selected.len() > 1 {
                // The whole selection, about the middle of its box, and with
                // it the arrows it holds at both ends (bends and all).
                let ((lo, hi), _) = self.group_handle().unwrap();
                let center = (lo + hi) * 0.5;
                let turning = self.selection_with_labels();
                let held = |b: Option<u64>| b.is_some_and(|b| turning.contains(&b));
                let originals: Vec<Element> = self
                    .elements
                    .iter()
                    .filter(|e| !e.deleted && e.container.is_none())
                    .filter(|e| turning.contains(&e.id) || (e.kind == Kind::Arrow && held(e.start_bind) && held(e.end_bind)))
                    .cloned()
                    .collect();
                let d = at - center;
                self.drag = Drag::Turn { center, from: d.y.atan2(d.x), originals };
                return;
            }
            let original = Box::new(self.get(self.selected[0]).unwrap().clone());
            self.drag = Drag::Resize {
                handle,
                grab: at - p,
                original,
            };
            return;
        }
        match self.element_at(p) {
            Some(id) => {
                // A group's member takes the whole group.
                let members = self.group_of(id);
                if mods.shift || self.several {
                    if self.selected.contains(&id) {
                        self.selected.retain(|s| !members.contains(s));
                        return;
                    }
                    self.selected.extend(members);
                } else if !self.selected.contains(&id) {
                    self.selected = members;
                }
                // (a label goes with its shape)
                let selected = self.selection_with_labels();
                // With it, arrows held at both ends by what moves, bends and all.
                let moving = &selected;
                let carried = self.elements.iter().filter(|e| {
                    !e.deleted
                        && !e.locked
                        && e.kind == Kind::Arrow
                        && !moving.contains(&e.id)
                        && [e.start_bind, e.end_bind].iter().all(|b| b.is_some_and(|b| moving.contains(&b)))
                });
                let originals = self
                    .selected
                    .iter()
                    .filter_map(|&id| self.get(id))
                    .chain(carried)
                    .map(|e| (e.id, e.origin()))
                    .collect();
                self.drag = Drag::Move { start: p, originals };
            }
            None => {
                let before = if mods.shift || self.several { self.selected.clone() } else { Vec::new() };
                self.selected = before.clone();
                self.drag = Drag::Select { start: p, now: p, before };
            }
        }
    }

    fn drag_to(&mut self, screen: Vector2) {
        self.pointer = screen;
        let p = self.view.to_board(screen);
        let zoom = self.view.zoom;
        let snap_angles = self.snap_angles;
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => {}
            Drag::Text => {
                self.drag_field(screen, TouchPhase::Move);
                self.drag = Drag::Text;
            }
            Drag::Layer { id, start, to } => {
                // Once it has moved a little: before the row whose middle is
                // below the pointer.
                let moved = to.is_some() || (screen.y - start).abs() > 6.0 * self.view.sf;
                let to = moved.then(|| self.layer_slot(screen.y));
                self.drag = Drag::Layer { id, start, to };
            }
            Drag::Turn { center, from, originals } => {
                let d = p - center;
                let by = snap_angle(d.y.atan2(d.x) - from, snap_angles);
                for original in &originals {
                    if let Some(el) = self.get_mut(original.id) {
                        turn_about(el, original, center, by);
                    }
                }
                self.drag = Drag::Turn { center, from, originals };
            }
            Drag::Create { id, origin } => {
                // Its far corner or end to the grid; a line's way to the
                // angle step.
                let p = match self.get(id).map(|e| e.kind) {
                    Some(Kind::Freedraw) | None => p,
                    Some(Kind::Arrow | Kind::Line) if snap_angles => {
                        let d = self.snap(p) - origin;
                        let angle = snap_angle(d.y.atan2(d.x), true);
                        origin + turn(Vector2::new(d.length(), 0.0), angle)
                    }
                    Some(_) => self.snap(p),
                };
                if let Some(el) = self.get_mut(id) {
                    match el.kind {
                        Kind::Arrow | Kind::Line => *el.points.last_mut().unwrap() = p - origin,
                        Kind::Freedraw => {
                            let local = p - origin;
                            if local.distance_to(*el.points.last().unwrap()) > 1.5 / zoom {
                                el.points.push(local);
                            }
                        }
                        _ => {
                            el.x = origin.x.min(p.x);
                            el.y = origin.y.min(p.y);
                            el.w = (p.x - origin.x).abs();
                            el.h = (p.y - origin.y).abs();
                        }
                    }
                    el.version += 1;
                }
                self.drag = Drag::Create { id, origin };
                // An arrow's end snaps to a connector as it passes.
                if self.get(id).is_some_and(|e| e.kind == Kind::Arrow) {
                    self.snap_end(id, true, screen);
                }
            }
            Drag::Move { start, originals } => {
                let mut d = p - start;
                // The first thing's corner to the grid; the rest with it.
                if let Some(&(_, o)) = originals.first() {
                    d = self.snap(o + d) - o;
                }
                // An arrow dragged without what it is attached to comes
                // loose, once it moves (a click on it leaves it attached).
                if d.length() > 0.0 {
                    let mut moving: Vec<u64> = originals.iter().map(|o| o.0).collect();
                    moving.extend(originals.iter().filter_map(|o| self.label_of(o.0)));
                    for &(id, _) in &originals {
                        if let Some(el) = self.get_mut(id) {
                            if el.start_bind.is_some_and(|b| !moving.contains(&b)) {
                                el.start_bind = None;
                            }
                            if el.end_bind.is_some_and(|b| !moving.contains(&b)) {
                                el.end_bind = None;
                            }
                        }
                    }
                }
                for &(id, o) in &originals {
                    if let Some(el) = self.get_mut(id) {
                        el.x = o.x + d.x;
                        el.y = o.y + d.y;
                        el.version += 1;
                    }
                }
                self.drag = Drag::Move { start, originals };
            }
            Drag::Resize { handle, grab, original } => {
                let mut target = p + grab;
                // To the grid: a box's corner (its handle stands off it), a
                // line's end or bend.
                match handle {
                    Handle::Corner(c) if original.angle == 0.0 && original.kind != Kind::Freedraw => {
                        let pad = 4.0 / zoom;
                        let off = [Vector2::new(-pad, -pad), Vector2::new(pad, -pad), Vector2::new(pad, pad), Vector2::new(-pad, pad)][c];
                        target = self.snap(target - off) + off;
                    }
                    Handle::Start | Handle::End | Handle::Point(_) | Handle::Mid(_) => target = self.snap(target),
                    _ => {}
                }
                if let Some(el) = self.get_mut(original.id) {
                    resize(el, &original, handle, target, 4.0 / zoom, snap_angles);
                }
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) {
                    self.snap_end(original.id, handle == Handle::End, screen);
                }
                self.drag = Drag::Resize { handle, grab, original };
            }
            Drag::Select { start, before, .. } => {
                let (lo, hi) = (
                    Vector2::new(start.x.min(p.x), start.y.min(p.y)),
                    Vector2::new(start.x.max(p.x), start.y.max(p.y)),
                );
                let mut selected = before.clone();
                let mut caught = Vec::new();
                for el in self.elements.iter().filter(|e| !e.deleted && !e.hidden && !e.locked && e.container.is_none()) {
                    let (a, b) = el.bounds();
                    if a.x >= lo.x && a.y >= lo.y && b.x <= hi.x && b.y <= hi.y {
                        caught.push(el.id);
                    }
                }
                // (a group's member caught takes its whole group)
                for id in caught {
                    for m in self.group_of(id) {
                        if !selected.contains(&m) {
                            selected.push(m);
                        }
                    }
                }
                self.selected = selected;
                self.drag = Drag::Select { start, now: p, before };
            }
            Drag::Pan { start, scroll } => {
                self.view.scroll = scroll - (screen - start) * (1.0 / self.view.scale());
                self.drag = Drag::Pan { start, scroll };
            }
        }
    }

    fn release(&mut self, screen: Vector2) {
        if matches!(self.drag, Drag::Text) {
            self.drag = Drag::None;
            self.drag_field(screen, TouchPhase::End);
            return;
        }
        self.drag_to(screen);
        let p = self.view.to_board(screen);
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Layer { id, to: Some(to), .. } => self.move_layer(id, to),
            Drag::Create { id, .. } => {
                let Some(el) = self.get(id).cloned() else { return };
                let tiny = match el.kind {
                    Kind::Arrow | Kind::Line => el.points.last().unwrap().length() < 3.0,
                    Kind::Freedraw => el.points.len() < 2,
                    _ => el.w < 3.0 && el.h < 3.0,
                };
                if tiny {
                    // Never committed, so it goes without a trace.
                    self.elements.retain(|e| e.id != id);
                    self.selected.clear();
                    return;
                }
                // Snapped to a connector: held there. Else on a shape, wherever.
                if el.kind == Kind::Arrow && el.end_anchor.is_none() {
                    let end = self.bind_target(p, id);
                    self.get_mut(id).unwrap().end_bind = end;
                }
                if el.kind != Kind::Freedraw {
                    self.tool = Tool::Select;
                }
                self.commit();
            }
            Drag::Resize { handle, original, .. } => {
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) {
                    let bind = self.bind_target(p, original.id);
                    let el = self.get_mut(original.id).unwrap();
                    if handle == Handle::Start && el.start_anchor.is_none() {
                        el.start_bind = bind;
                    } else if handle == Handle::End && el.end_anchor.is_none() {
                        el.end_bind = bind;
                    }
                }
                self.commit();
            }
            Drag::Move { .. } | Drag::Turn { .. } => self.commit(),
            _ => {}
        }
    }

    fn key(&mut self, key: &str, text: Option<&str>, mods: Mods) {
        let cmd = mods.meta || mods.control;
        if self.editing.is_some() {
            self.edit_key(key, text, mods);
            return;
        }
        let k = key.to_lowercase();
        if cmd {
            match k.as_str() {
                "z" if mods.shift => self.step_history(false),
                "z" => self.step_history(true),
                "y" => self.step_history(false),
                "s" => self.save(),
                "e" => self.export(),
                "a" => self.select_all(),
                "d" => self.duplicate(),
                "g" if mods.shift => self.ungroup_selection(),
                "g" => self.group_selection(),
                // A page's clipboard is the page's (its copy, cut and paste
                // events); a window's, threers-ui's for this thread.
                "c" | "x" if !self.host_clipboard => {
                    if let Some(text) = if k == "x" { self.cut_selection() } else { self.copy_selection() } {
                        with_clipboard(|c| c.write(&text));
                    }
                }
                "v" if !self.host_clipboard => {
                    if let Some(text) = with_clipboard(|c| c.read()) {
                        self.paste_text(&text, None);
                    }
                }
                "0" => self.zoom_at(self.centre(), 1.0 / self.view.zoom),
                "=" | "+" => self.zoom_at(self.centre(), 1.25),
                "-" => self.zoom_at(self.centre(), 0.8),
                _ => {}
            }
            return;
        }
        match key {
            "Backspace" | "Delete" => self.delete_selection(),
            // The grid, on and off.
            "g" | "G" => self.grid = !self.grid,
            "Escape" => {
                self.menu_open = false;
                self.several = false;
                self.selected.clear();
                self.tool = Tool::Select;
            }
            "Enter" => {
                if let [id] = self.selected[..] {
                    match self.get(id).map(|e| e.kind) {
                        Some(Kind::Text) => {
                            let text = self.get(id).unwrap().text.clone();
                            self.editing = Some(Editing::new(id, &text, self.view.sf));
                        }
                        Some(k) if k.is_box() || matches!(k, Kind::Arrow | Kind::Line) => self.edit_label(id),
                        _ => {}
                    }
                }
            }
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" => {
                let step = if mods.shift { 10.0 } else { 1.0 };
                let d = match key {
                    "ArrowLeft" => Vector2::new(-step, 0.0),
                    "ArrowRight" => Vector2::new(step, 0.0),
                    "ArrowUp" => Vector2::new(0.0, -step),
                    _ => Vector2::new(0.0, step),
                };
                for id in self.selected.clone() {
                    let el = self.get_mut(id).unwrap();
                    el.x += d.x;
                    el.y += d.y;
                    el.version += 1;
                }
                self.commit();
            }
            "[" | "]" => self.restack(key == "]"),
            _ => {
                let index = k.parse::<usize>().ok().filter(|n| (1..=TOOLS.len()).contains(n));
                let tool = index
                    .map(|n| TOOLS[n - 1].0)
                    .or_else(|| TOOLS.iter().find(|(_, letter)| *letter == k).map(|(t, _)| *t));
                if let Some(tool) = tool {
                    self.tool = tool;
                    if tool != Tool::Select {
                        self.selected.clear();
                    }
                }
            }
        }
    }

    fn delete_selection(&mut self) {
        for id in self.selection_with_labels() {
            if let Some(el) = self.get_mut(id) {
                el.deleted = true;
                el.version += 1;
            }
        }
        self.selected.clear();
        self.commit();
    }

    fn centre(&self) -> Vector2 {
        Vector2::new(self.size.0 as f32 * 0.5, self.size.1 as f32 * 0.5)
    }

    /// `id` and the rest of its group (the shapes, texts and lines of it: a
    /// label goes with its shape).
    fn group_of(&self, id: u64) -> Vec<u64> {
        match self.get(id).and_then(|e| e.group) {
            Some(g) => self
                .elements
                .iter()
                .filter(|e| !e.deleted && !e.hidden && !e.locked && e.container.is_none() && e.group == Some(g))
                .map(|e| e.id)
                .collect(),
            None => vec![id],
        }
    }

    /// What is selected in the units it moves in: each group whole, and
    /// each thing not in one by itself.
    fn units(&self) -> Vec<Vec<u64>> {
        let mut out: Vec<(Option<u64>, Vec<u64>)> = Vec::new();
        for &id in &self.selected {
            let g = self.get(id).and_then(|e| e.group);
            match out.iter_mut().find(|u| g.is_some() && u.0 == g) {
                Some(u) => u.1.push(id),
                None => out.push((g, vec![id])),
            }
        }
        out.into_iter().map(|u| u.1).collect()
    }

    /// The box round `ids`.
    fn bounds_of(&self, ids: &[u64]) -> (Vector2, Vector2) {
        ids.iter().filter_map(|&id| self.get(id)).map(Element::bounds).fold(
            (Vector2::new(f32::MAX, f32::MAX), Vector2::new(f32::MIN, f32::MIN)),
            |(a, b), (c, d)| (Vector2::new(a.x.min(c.x), a.y.min(c.y)), Vector2::new(b.x.max(d.x), b.y.max(d.y))),
        )
    }

    /// What the layers panel lists: everything but labels, the front first.
    fn layer_ids(&self) -> Vec<u64> {
        self.elements.iter().rev().filter(|e| !e.deleted && e.container.is_none()).map(|e| e.id).collect()
    }

    /// A layer's name: its text (a shape's, its label's), else its kind.
    fn layer_name(&self, id: u64) -> String {
        let Some(el) = self.get(id) else { return String::new() };
        let text = if el.kind == Kind::Text { Some(el.text.as_str()) } else { self.label_of(id).and_then(|l| self.get(l)).map(|l| l.text.as_str()) };
        let line = text.and_then(|t| t.lines().find(|l| !l.trim().is_empty())).map(str::trim);
        // An arrow without words, by what it joins.
        let joined = match (el.kind, line, el.start_bind, el.end_bind) {
            (Kind::Arrow | Kind::Line, None, Some(a), Some(b)) if a != id && b != id => {
                Some(format!("{} → {}", self.layer_name(a), self.layer_name(b)))
            }
            _ => None,
        };
        let line = line.map(str::to_string).or(joined);
        let line = line.as_deref();
        match line {
            Some(l) if l.chars().count() > 24 => format!("{}…", l.chars().take(23).collect::<String>()),
            Some(l) => l.to_string(),
            None => match el.kind {
                Kind::Freedraw => "Drawing".into(),
                Kind::Image => "Picture".into(),
                k => {
                    let n = k.name();
                    n[..1].to_uppercase() + &n[1..]
                }
            },
        }
    }

    /// A layer hidden or shown (`lock`: locked or unlocked), its labels with
    /// it; out of the selection while it is.
    fn toggle_layer(&mut self, id: u64, lock: bool) {
        let Some(el) = self.get(id) else { return };
        let on = if lock { !el.locked } else { !el.hidden };
        let ids: Vec<u64> = self.elements.iter().filter(|e| e.id == id || e.container == Some(id)).map(|e| e.id).collect();
        for i in &ids {
            let el = self.get_mut(*i).unwrap();
            if lock {
                el.locked = on;
            } else {
                el.hidden = on;
            }
            el.version += 1;
        }
        if on {
            self.selected.retain(|s| !ids.contains(s));
        }
        self.commit();
    }

    /// Where in the layers list a row let go at `y` (down the screen) goes:
    /// before the first row shown whose middle is below it.
    fn layer_slot(&self, y: f32) -> usize {
        let rows: Vec<[f32; 4]> =
            self.ui_layout().items.iter().filter(|i| matches!(i.action, UiAction::Layer(_))).map(|i| i.rect).collect();
        let from = self.layers_from.min(self.layer_ids().len().saturating_sub(1));
        from + rows.iter().take_while(|r| r[1] + r[3] * 0.5 < y).count()
    }

    /// `id` (with its labels) moved to place `to` in the layers list (before
    /// that row; past the end, behind everything).
    fn move_layer(&mut self, id: u64, to: usize) {
        let list = self.layer_ids();
        let Some(at) = list.iter().position(|&l| l == id) else { return };
        if to == at || to == at + 1 {
            return;
        }
        let moving: Vec<u64> = self.elements.iter().filter(|e| e.id == id || e.container == Some(id)).map(|e| e.id).collect();
        let (picked, mut rest): (Vec<Element>, Vec<Element>) =
            self.elements.drain(..).partition(|e| moving.contains(&e.id));
        // In front of the row it goes before: just past it and its labels.
        let index = match list.get(to) {
            Some(&over) => rest.iter().rposition(|e| e.id == over || e.container == Some(over)).map_or(0, |i| i + 1),
            None => 0,
        };
        rest.splice(index..index, picked);
        self.elements = rest;
        for id in moving {
            if let Some(el) = self.get_mut(id) {
                el.version += 1;
            }
        }
        self.commit();
    }

    /// A layer's row pressed: it (its group) selected, or with `add`, added
    /// to the selection or taken from it.
    fn pick_layer(&mut self, id: u64, add: bool) {
        if self.get(id).is_none_or(|e| e.hidden || e.locked) {
            return;
        }
        self.tool = Tool::Select;
        let members = self.group_of(id);
        if !add {
            self.selected = members;
        } else if self.selected.contains(&id) {
            self.selected.retain(|s| !members.contains(s));
        } else {
            self.selected.extend(members);
        }
    }

    /// Everything on the board selected.
    fn select_all(&mut self) {
        self.tool = Tool::Select;
        self.selected =
            self.elements.iter().filter(|e| !e.deleted && !e.hidden && !e.locked && e.container.is_none()).map(|e| e.id).collect();
    }

    /// What is selected (with its labels) over everything else, or under.
    fn restack(&mut self, front: bool) {
        if self.selected.is_empty() {
            return;
        }
        let moving = self.selection_with_labels();
        let (mut picked, rest): (Vec<Element>, Vec<Element>) =
            self.elements.drain(..).partition(|e| moving.contains(&e.id));
        self.elements = if front {
            let mut all = rest;
            all.append(&mut picked);
            all
        } else {
            picked.extend(rest);
            picked
        };
        for id in moving {
            if let Some(el) = self.get_mut(id) {
                el.version += 1;
            }
        }
        self.commit();
    }

    /// What is selected made one group (groups in it merged into it).
    fn group_selection(&mut self) {
        if self.units().len() < 2 {
            return;
        }
        let g = self.next_id;
        self.next_id += 1;
        for id in self.selected.clone() {
            if let Some(el) = self.get_mut(id) {
                el.group = Some(g);
                el.version += 1;
            }
        }
        self.commit();
    }

    /// The groups of what is selected undone (it stays selected).
    fn ungroup_selection(&mut self) {
        for id in self.selected.clone() {
            if let Some(el) = self.get_mut(id).filter(|e| e.group.is_some()) {
                el.group = None;
                el.version += 1;
            }
        }
        self.commit();
    }

    /// What is selected lined up by its edges or middles, or spaced out
    /// evenly: each group moved whole, its labels and arrows following.
    fn arrange(&mut self, how: Arrange) {
        let units = self.units();
        let spread = matches!(how, Arrange::SpreadX | Arrange::SpreadY);
        if units.len() < if spread { 3 } else { 2 } {
            return;
        }
        let (lo, hi) = self.bounds_of(&self.selected.clone());
        let boxes: Vec<(Vector2, Vector2)> = units.iter().map(|u| self.bounds_of(u)).collect();
        let mut moves: Vec<Vector2> = vec![Vector2::new(0.0, 0.0); units.len()];
        match how {
            Arrange::Left => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.x = lo.x - b.0.x),
            Arrange::Right => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.x = hi.x - b.1.x),
            Arrange::Center => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.x = (lo.x + hi.x - b.0.x - b.1.x) * 0.5),
            Arrange::Top => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.y = lo.y - b.0.y),
            Arrange::Bottom => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.y = hi.y - b.1.y),
            Arrange::Middle => moves.iter_mut().zip(&boxes).for_each(|(m, b)| m.y = (lo.y + hi.y - b.0.y - b.1.y) * 0.5),
            Arrange::SpreadX | Arrange::SpreadY => {
                // The outermost two stay; the gaps between all made the same.
                let across = how == Arrange::SpreadX;
                let span = |b: &(Vector2, Vector2)| if across { (b.0.x, b.1.x) } else { (b.0.y, b.1.y) };
                let mut order: Vec<usize> = (0..units.len()).collect();
                order.sort_by(|&a, &b| {
                    let (sa, ea) = span(&boxes[a]);
                    let (sb, eb) = span(&boxes[b]);
                    (sa + ea).total_cmp(&(sb + eb))
                });
                let total: f32 = boxes.iter().map(|b| span(b).1 - span(b).0).sum();
                let first = order.iter().map(|&i| span(&boxes[i]).0).fold(f32::MAX, f32::min);
                let last = order.iter().map(|&i| span(&boxes[i]).1).fold(f32::MIN, f32::max);
                let gap = ((last - first) - total) / (units.len() - 1) as f32;
                let mut at = first;
                for &i in &order {
                    let (s, e) = span(&boxes[i]);
                    let d = at - s;
                    if across {
                        moves[i].x = d;
                    } else {
                        moves[i].y = d;
                    }
                    at += (e - s) + gap;
                }
            }
        }
        for (unit, d) in units.iter().zip(moves) {
            if d.length() < 1e-6 {
                continue;
            }
            for &id in unit {
                if let Some(el) = self.get_mut(id) {
                    el.x += d.x;
                    el.y += d.y;
                    el.version += 1;
                }
            }
        }
        self.commit();
    }

    /// The selection as a board's text — its labels, its pictures and the
    /// arrows between its shapes with it — for the clipboard; `None` with
    /// nothing selected.
    fn copy_selection(&self) -> Option<String> {
        if self.selected.is_empty() {
            return None;
        }
        let mut ids = self.selection_with_labels();
        let held = |b: Option<u64>| b.is_some_and(|b| ids.contains(&b));
        let arrows: Vec<u64> = self
            .elements
            .iter()
            .filter(|e| !e.deleted && e.kind == Kind::Arrow && !ids.contains(&e.id) && held(e.start_bind) && held(e.end_bind))
            .map(|e| e.id)
            .collect();
        ids.extend(arrows);
        let copied: Vec<Element> = self.elements.iter().filter(|e| !e.deleted && ids.contains(&e.id)).cloned().collect();
        Some(save_text(&copied))
    }

    /// [`copy_selection`](Self::copy_selection), and the selection deleted.
    fn cut_selection(&mut self) -> Option<String> {
        let text = self.copy_selection()?;
        self.delete_selection();
        Some(text)
    }

    /// Text from the clipboard: a board's (what was copied here or on
    /// another board) goes on as its elements, with new numbers, held to
    /// each other as they were and to nothing else, their middle at `at`
    /// (else where the pointer is, or the view's middle) and selected; other
    /// text, as a text there.
    fn paste_text(&mut self, text: &str, at: Option<Vector2>) -> bool {
        let at = at.unwrap_or_else(|| {
            let p = self.pointer;
            let inside = p.x > 0.0 && p.y > 0.0 && p.x < self.size.0 as f32 && p.y < self.size.1 as f32;
            self.view.to_board(if inside { p } else { self.centre() })
        });
        let pasted = match load_text(text) {
            Ok(elements) if !elements.is_empty() => elements,
            Ok(_) => return false,
            Err(_) => {
                // Plain text: a text of it.
                let text = text.trim_end();
                if text.is_empty() {
                    return false;
                }
                let mut el = self.new_element(Kind::Text, self.snap(at));
                el.text = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
                el.background = None;
                let id = self.add(el);
                self.layout();
                let middle = self.get(id).unwrap().center();
                let el = self.get_mut(id).unwrap();
                el.x += at.x - middle.x;
                el.y += at.y - middle.y;
                self.selected = vec![id];
                self.commit();
                return true;
            }
        };
        let mut map = HashMap::new();
        for e in &pasted {
            map.insert(e.id, self.next_id);
            self.next_id += 1;
        }
        // Their middle where it goes (to the grid, where it is on).
        let (lo, hi) = pasted.iter().map(Element::bounds).fold(
            (Vector2::new(f32::MAX, f32::MAX), Vector2::new(f32::MIN, f32::MIN)),
            |(a, b), (c, d)| (Vector2::new(a.x.min(c.x), a.y.min(c.y)), Vector2::new(b.x.max(d.x), b.y.max(d.y))),
        );
        let shift = self.snap(at - (hi - lo) * 0.5) - lo;
        let mut groups = HashMap::new();
        for g in pasted.iter().filter_map(|e| e.group) {
            groups.entry(g).or_insert_with(|| {
                self.next_id += 1;
                self.next_id - 1
            });
        }
        let mut placed: Vec<Element> = pasted
            .into_iter()
            .map(|mut e| {
                e.id = map[&e.id];
                e.group = e.group.and_then(|g| groups.get(&g).copied());
                e.version = 1;
                e.x += shift.x;
                e.y += shift.y;
                e.container = e.container.and_then(|c| map.get(&c).copied());
                (e.start_bind, e.start_anchor) = match e.start_bind.and_then(|b| map.get(&b).copied()) {
                    Some(b) => (Some(b), e.start_anchor),
                    None => (None, None),
                };
                (e.end_bind, e.end_anchor) = match e.end_bind.and_then(|b| map.get(&b).copied()) {
                    Some(b) => (Some(b), e.end_anchor),
                    None => (None, None),
                };
                e
            })
            .collect();
        self.selected = placed.iter().filter(|e| e.container.is_none()).map(|e| e.id).collect();
        self.elements.append(&mut placed);
        self.tool = Tool::Select;
        self.commit();
        true
    }

    fn duplicate(&mut self) {
        let ids = self.selection_with_labels();
        let mut map = HashMap::new();
        for &id in &ids {
            map.insert(id, self.next_id);
            self.next_id += 1;
        }
        let offset = 16.0;
        let originals: Vec<Element> = ids.iter().filter_map(|&id| self.get(id).cloned()).collect();
        // Copies of a group are a group of their own.
        let mut groups = HashMap::new();
        for g in originals.iter().filter_map(|e| e.group) {
            groups.entry(g).or_insert_with(|| {
                self.next_id += 1;
                self.next_id - 1
            });
        }
        let copies: Vec<Element> = originals
            .into_iter()
            .map(|mut e| {
                e.id = map[&e.id];
                e.group = e.group.and_then(|g| groups.get(&g).copied());
                e.seed = self.seeds.next_u64();
                e.version = 1;
                e.x += offset;
                e.y += offset;
                e.container = e.container.and_then(|c| map.get(&c).copied());
                e.start_bind = e.start_bind.and_then(|c| map.get(&c).copied());
                e.end_bind = e.end_bind.and_then(|c| map.get(&c).copied());
                e
            })
            .collect();
        self.selected = copies.iter().filter(|e| e.container.is_none()).map(|e| e.id).collect();
        self.elements.extend(copies);
        self.commit();
    }

    // -- text --------------------------------------------------------------

    fn start_text(&mut self, at: Vector2, container: Option<u64>) {
        let mut el = self.new_element(Kind::Text, at - Vector2::new(0.0, self.style.font_size * LINE * 0.5));
        el.container = container;
        if container.is_some() {
            el.align = Align::Center;
        }
        el.background = None;
        if let Some(c) = container.and_then(|c| self.get(c)) {
            el.stroke = c.stroke;
        }
        let id = self.add(el);
        self.selected = vec![container.unwrap_or(id)];
        self.editing = Some(Editing::new(id, "", self.view.sf));
    }

    fn edit_label(&mut self, container: u64) {
        match self.label_of(container) {
            Some(id) => {
                let text = self.get(id).unwrap().text.clone();
                self.editing = Some(Editing::new(id, &text, self.view.sf));
            }
            None => {
                let c = self.get(container).unwrap();
                let centre = if c.kind.is_path() { path_middle(c) } else { c.center() };
                self.start_text(centre, Some(container));
            }
        }
    }

    /// Where the text being typed is laid out, on screen.
    fn text_layout(&mut self, id: u64) -> Option<TextLayout> {
        let el = self.get(id)?.clone();
        let scale = self.view.scale();
        let m = pen(&mut self.pens, el.family);
        text_font(m, &el, el.font_size);
        // A line is measured without the spaces it ends in: those are added.
        let space = m.measure_line("x x").0 - m.measure_line("xx").0;
        let mut lines = Vec::new();
        let mut first = 0;
        for line in el.text.split('\n') {
            let mut xs = vec![0.0];
            for (i, c) in line.char_indices() {
                let prefix = &line[..i + c.len_utf8()];
                let kept = prefix.trim_end_matches(' ');
                let width = if kept.is_empty() { 0.0 } else { m.measure_line(kept).0 };
                xs.push((width + (prefix.len() - kept.len()) as f32 * space) * scale);
            }
            let n = xs.len() - 1;
            // Moved across as the text is aligned (by the line as drawn).
            let kept = line.trim_end_matches(' ');
            let drawn = if kept.is_empty() { 0.0 } else { m.measure_line(kept).0 * scale };
            let shift = (el.w * scale - drawn).max(0.0) * el.align.share();
            lines.push((first, xs.into_iter().map(|x| x + shift).collect()));
            first += n + 1;
        }
        plain_font(m);
        Some(TextLayout {
            origin: self.view.to_screen(el.origin()),
            line: el.font_size * LINE * scale,
            lines,
        })
    }

    /// Run `f` on the field being typed in and its finger's state, with its
    /// layout, and put what it typed into the element.
    fn with_field<R>(&mut self, f: impl FnOnce(&mut Editing, &TextLayout) -> R) -> Option<R> {
        let id = self.editing.as_ref()?.id;
        let layout = self.text_layout(id)?;
        let mut edit = self.editing.take()?;
        let out = f(&mut edit, &layout);
        self.editing = Some(edit);
        self.sync_field();
        Some(out)
    }

    /// The element takes the field's text.
    fn sync_field(&mut self) {
        let Some(edit) = &self.editing else { return };
        let (id, text) = (edit.id, edit.field.text.clone());
        if let Some(el) = self.get_mut(id)
            && el.text != text
        {
            el.text = text;
            el.version += 1;
            self.layout();
        }
    }

    /// Whether `screen` is on the text being typed, or the shape it labels.
    fn on_field(&self, screen: Vector2) -> bool {
        let Some(edit) = &self.editing else { return false };
        let p = self.view.to_board(screen);
        let Some(el) = self.get(edit.id) else { return false };
        let pad = 8.0 / self.view.zoom;
        let (lo, hi) = el.bounds();
        let near = p.x > lo.x - pad && p.y > lo.y - pad && p.x < hi.x + pad && p.y < hi.y + pad;
        near || el.container.and_then(|c| self.get(c)).is_some_and(|c| outline_distance(c, p) < 0.0)
    }

    /// A press while typing: on the edit menu, the text or its handles, it
    /// edits (and says so); elsewhere, the typing is over.
    fn press_field(&mut self, screen: Vector2, clicks: u32, mods: Mods) -> bool {
        if let Some(action) = self.edit_menu().into_iter().find(|(r, _)| inside_box(*r, screen)).map(|(_, a)| a) {
            self.edit_action(action);
            return true;
        }
        let (touch, now) = (self.touch, self.now as f64);
        let on = self.on_field(screen);
        let claimed = self
            .with_field(|edit, layout| {
                if touch {
                    let wants = edit.touch.wants(&edit.field, screen.x, screen.y, on, &mut |i| layout.caret(i));
                    if wants {
                        edit.touch.touch(
                            &mut edit.field,
                            TouchPhase::Start,
                            screen.x,
                            screen.y,
                            now,
                            &mut |x, y| layout.index_at(x, y),
                            &mut |i| layout.caret(i),
                        );
                    }
                    wants
                } else if on {
                    edit.field.pointer_down(layout.index_at(screen.x, screen.y), clicks, mods.shift);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if claimed {
            self.drag = Drag::Text;
        }
        claimed
    }

    /// The press on the text moved to `screen`, or let go there.
    fn drag_field(&mut self, screen: Vector2, phase: TouchPhase) {
        let (touch, now) = (self.touch, self.now as f64);
        self.with_field(|edit, layout| {
            if touch {
                edit.touch.touch(
                    &mut edit.field,
                    phase,
                    screen.x,
                    screen.y,
                    now,
                    &mut |x, y| layout.index_at(x, y),
                    &mut |i| layout.caret(i),
                );
            } else if phase == TouchPhase::End {
                edit.field.pointer_up();
            } else {
                edit.field.pointer_drag(layout.index_at(screen.x, screen.y));
            }
        });
    }

    /// The edit menu, while it shows: each choice and its box on screen,
    /// above the selection (below it when there is no room).
    fn edit_menu(&mut self) -> Vec<([f32; 4], EditAction)> {
        let Some(edit) = &self.editing else { return Vec::new() };
        let Some(actions) = edit.touch.menu(&edit.field) else { return Vec::new() };
        let actions: Vec<EditAction> = actions.into_iter().filter(|a| EDIT_ACTIONS.contains(a)).collect();
        let (lo, hi) = edit.field.selection();
        let Some(layout) = self.text_layout(edit.id) else { return Vec::new() };
        let u = self.view.sf;
        let (a, b) = (layout.caret(lo), layout.caret(hi));
        let (h, pad) = (38.0 * u, 13.0 * u);
        self.measure.text_size(14.0 * u);
        let widths: Vec<f32> = actions.iter().map(|a| self.measure.measure_line(a.label()).0 + 2.0 * pad).collect();
        let total: f32 = widths.iter().sum();
        let mid = (a.x + b.x) * 0.5;
        let x0 = (mid - total * 0.5).clamp(8.0 * u, (self.size.0 as f32 - total - 8.0 * u).max(8.0 * u));
        let above = a.y - h - 12.0 * u;
        let y = if above > 60.0 * u { above } else { b.y + b.height + 30.0 * u };
        let mut x = x0;
        actions
            .into_iter()
            .zip(widths)
            .map(|(action, w)| {
                let r = [x, y, x + w, y + h];
                x += w;
                (r, action)
            })
            .collect()
    }

    fn edit_action(&mut self, action: EditAction) {
        let host = self.host_clipboard;
        let mut copied = None;
        let mut paste = false;
        self.with_field(|edit, _| match edit.touch.apply(&mut edit.field, action) {
            Some(Request::Copy(text)) => copied = Some(text),
            Some(Request::Paste) => paste = true,
            _ => {}
        });
        if let Some(text) = copied {
            if host {
                self.clipboard_out = Some(text);
            } else {
                with_clipboard(|c| c.write(&text));
            }
        }
        if paste {
            if host {
                self.paste_requested = true;
            } else if let Some(text) = with_clipboard(|c| c.read()) {
                self.paste(&text);
            }
        }
    }

    /// Text from the clipboard: into the text being typed, or else onto the
    /// board ([`paste_text`](Self::paste_text)).
    fn paste(&mut self, text: &str) {
        if self.editing.is_none() {
            self.paste_text(text, None);
            return;
        }
        let clean: String = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
        self.with_field(|edit, _| {
            edit.field.paste(&clean);
            edit.touch.dismiss();
        });
    }

    fn edit_key(&mut self, key: &str, typed: Option<&str>, mods: Mods) {
        let cmd = mods.meta || mods.control;
        let km = KeyModifiers { shift: mods.shift, control: mods.control, alt: mods.alt, meta: mods.meta };
        let host = self.host_clipboard;
        let mut done = false;
        self.with_field(|edit, layout| {
            edit.touch.dismiss();
            let field = &mut edit.field;
            match key {
                "Escape" => done = true,
                "Enter" if cmd => done = true,
                "Enter" => field.paste("\n"),
                // Up and down a line, where the caret's x falls on it.
                "ArrowUp" | "ArrowDown" if !cmd => {
                    let c = layout.caret(field.caret);
                    let dy = if key == "ArrowUp" { -layout.line } else { layout.line };
                    let row = layout.row_of(field.caret) as isize + dy.signum() as isize;
                    let to = if row < 0 {
                        0
                    } else if row as usize >= layout.lines.len() {
                        field.len()
                    } else {
                        layout.index_at(c.x, c.y + dy + layout.line * 0.5)
                    };
                    field.caret = to;
                    if !mods.shift {
                        field.anchor = to;
                    }
                }
                // A page's clipboard is the page's: its own copy and paste
                // reach the text through the text field it types into.
                "c" | "x" | "v" if cmd && host => {}
                _ => match field.key(key, km, |c| c == '\n' || !c.is_control()) {
                    FieldKey::Cancel => done = true,
                    FieldKey::Ignored if !cmd => {
                        if let Some(t) = typed {
                            field.paste(&t.chars().filter(|c| !c.is_control()).collect::<String>());
                        }
                    }
                    _ => {}
                },
            }
        });
        if done {
            self.finish_editing();
        }
    }

    fn finish_editing(&mut self) {
        let Some(Editing { id, .. }) = self.editing.take() else { return };
        if matches!(self.drag, Drag::Text) {
            self.drag = Drag::None;
        }
        if let Some(el) = self.get_mut(id)
            && el.text.trim().is_empty() {
                el.deleted = true;
                el.version += 1;
            }
        self.commit();
    }

    // A page's, for a phone's keyboard; a window types keys.
    #[allow(dead_code)]
    /// The text being typed, and its selection's anchor and caret in
    /// characters, for a host that types through a text field of its own (a
    /// phone's keyboard, an input method).
    fn editing_text(&self) -> Option<(String, usize, usize)> {
        let edit = self.editing.as_ref()?;
        Some((edit.field.text.clone(), edit.field.anchor, edit.field.caret))
    }

    #[allow(dead_code)]
    /// Replace the text being typed, and its selection (characters), as such
    /// a field holds them. Control characters other than newlines are dropped.
    fn set_editing_text(&mut self, text: &str, anchor: usize, caret: usize) {
        let keep = |c: &char| *c == '\n' || !c.is_control();
        // A position counted in what is kept.
        let at = |i: usize| text.chars().take(i).filter(keep).count();
        let (anchor, caret) = (at(anchor), at(caret));
        let clean: String = text.chars().filter(keep).collect();
        self.with_field(|edit, _| {
            if edit.field.text != clean {
                edit.field.text = clean;
                edit.touch.dismiss();
            }
            let n = edit.field.len();
            edit.field.anchor = anchor.min(n);
            edit.field.caret = caret.min(n);
        });
    }

    // -- the panel ---------------------------------------------------------

    /// What the panel shows: the first selected element's style, or the one
    /// new elements get.
    fn current(&self) -> Style {
        let mut s = self.style;
        if let Some(el) = self.selected.first().and_then(|&id| self.get(id)) {
            s.stroke = el.stroke;
            s.background = el.background;
            s.fill = el.fill;
            s.width = el.stroke_width;
            s.roughness = el.roughness;
            if el.kind == Kind::Arrow || el.kind == Kind::Line {
                s.heads = el.heads;
                s.elbow = el.elbow;
            }
        }
        if let Some(t) = self.text_targets().first().and_then(|&id| self.get(id)) {
            (s.font_size, s.bold, s.italic, s.underline, s.align, s.family) =
                (t.font_size, t.bold, t.italic, t.underline, t.align, t.family);
        }
        s
    }

    /// The texts formatting applies to: the one being typed, or the texts
    /// selected and the labels of what is.
    fn text_targets(&self) -> Vec<u64> {
        if let Some(edit) = &self.editing {
            return vec![edit.id];
        }
        self.selection_with_labels()
            .into_iter()
            .filter(|&id| self.get(id).is_some_and(|e| e.kind == Kind::Text))
            .collect()
    }

    /// Whether text formatting is worth offering.
    fn text_apply(&self) -> bool {
        self.tool == Tool::Text || !self.text_targets().is_empty()
    }

    fn formats_text(&self, action: UiAction) -> bool {
        matches!(
            action,
            UiAction::FontSize(_)
                | UiAction::Family(_)
                | UiAction::AddFont
                | UiAction::Text(_)
                | UiAction::Align(_)
                | UiAction::Stroke(_)
        )
    }

    /// Whether arrowheads are worth offering: an arrow or line is selected,
    /// or about to be drawn.
    fn heads_apply(&self) -> bool {
        matches!(self.tool, Tool::Arrow | Tool::Line)
            || self.selected.iter().any(|&id| self.get(id).is_some_and(|e| matches!(e.kind, Kind::Arrow | Kind::Line)))
    }

    fn active(&self, action: UiAction) -> bool {
        let s = self.current();
        match action {
            UiAction::Tool(t) => t == self.tool,
            UiAction::Stroke(c) => s.stroke == c,
            UiAction::Background(b) => s.background == b,
            UiAction::Fill(f) => s.fill == f,
            UiAction::Width(w) => s.width == w,
            UiAction::Rough(r) => s.roughness == r,
            UiAction::Heads(h) => s.heads == h,
            UiAction::Elbow(e) => s.elbow == e,
            UiAction::FontSize(f) => s.font_size == f,
            UiAction::Family(f) => s.family == f,
            UiAction::AddFont | UiAction::Arrange(_) => false,
            UiAction::Text(TextFlag::Bold) => s.bold,
            UiAction::Text(TextFlag::Italic) => s.italic,
            UiAction::Text(TextFlag::Underline) => s.underline,
            UiAction::Align(a) => s.align == a,
            UiAction::Command(Command::Menu) => self.menu_open,
            UiAction::Command(Command::Style) => self.style_open,
            UiAction::Command(Command::Theme(t)) => self.theme == t,
            UiAction::Command(Command::Han(c)) => self.han == c,
            UiAction::Command(Command::Grid) => self.grid,
            UiAction::Command(Command::Angles) => self.snap_angles,
            UiAction::Command(Command::Several) => self.several,
            UiAction::Command(Command::Layers) => self.layers_open,
            UiAction::Layer(id) => self.selected.contains(&id),
            UiAction::LayerHide(id) => self.get(id).is_some_and(|e| e.hidden),
            UiAction::LayerLock(id) => self.get(id).is_some_and(|e| e.locked),
            UiAction::LayersPage(_) => false,
            UiAction::Command(_) => false,
        }
    }

    /// Whether a button would do anything now.
    fn enabled(&self, action: UiAction) -> bool {
        match action {
            UiAction::Command(Command::Undo) => !self.undo.is_empty(),
            UiAction::Command(Command::Redo) => !self.redo.is_empty(),
            _ => true,
        }
    }

    fn run(&mut self, command: Command) {
        // The menu stays open for a theme, to see it and pick again.
        if !matches!(command, Command::Menu | Command::Theme(_) | Command::Han(_) | Command::Grid | Command::Angles | Command::Several) {
            self.menu_open = false;
        }
        match command {
            Command::Menu => {
                self.menu_open = !self.menu_open;
                self.style_open = false;
            }
            Command::Undo => self.step_history(true),
            Command::Redo => self.step_history(false),
            Command::Duplicate => self.duplicate(),
            Command::Delete => self.delete_selection(),
            Command::Style => {
                self.style_open = !self.style_open;
                if self.compact() {
                    self.layers_open = false;
                }
            }
            Command::Layers => {
                self.layers_open = !self.layers_open;
                self.layers_from = 0;
                if self.compact() {
                    self.style_open = false;
                }
            }
            Command::Open => self.open_requested = true,
            Command::UploadFont => self.font_requested = true,
            Command::InsertImage => self.image_requested = true,
            Command::Group => self.group_selection(),
            Command::Several => self.several = !self.several,
            Command::SelectAll => self.select_all(),
            Command::Front => self.restack(true),
            Command::Back => self.restack(false),
            Command::Ungroup => self.ungroup_selection(),
            Command::Copy | Command::Cut => {
                let text = if command == Command::Cut { self.cut_selection() } else { self.copy_selection() };
                if let Some(text) = text {
                    if self.host_clipboard {
                        self.clipboard_out = Some(text);
                    } else {
                        with_clipboard(|c| c.write(&text));
                    }
                }
            }
            Command::Paste => {
                if self.host_clipboard {
                    self.paste_requested = true;
                } else if let Some(text) = with_clipboard(|c| c.read()) {
                    self.paste_text(&text, None);
                }
            }
            Command::Save => self.save(),
            Command::ExportPng => self.export(),
            Command::ExportSvg => self.export_svg(),
            Command::ExportPdf => self.export_pdf(),
            Command::Theme(t) => self.theme = t,
            Command::Han(c) => self.set_han(c),
            Command::Grid => self.grid = !self.grid,
            Command::Angles => self.snap_angles = !self.snap_angles,
        }
    }

    fn apply(&mut self, action: UiAction) {
        if let UiAction::Command(c) = action {
            self.run(c);
            return;
        }
        self.menu_open = false;
        if let UiAction::LayersPage(on) = action {
            let shown = self.layers_shown().max(1);
            let n = self.layer_ids().len();
            self.layers_from = if on { (self.layers_from + shown).min(n.saturating_sub(1)) } else { self.layers_from.saturating_sub(shown) };
            return;
        }
        if let UiAction::Layer(id) = action {
            self.pick_layer(id, self.several);
            return;
        }
        if let UiAction::LayerHide(id) | UiAction::LayerLock(id) = action {
            self.toggle_layer(id, matches!(action, UiAction::LayerLock(_)));
            return;
        }
        if let UiAction::Arrange(how) = action {
            self.arrange(how);
            return;
        }
        if action == UiAction::AddFont {
            self.font_requested = true;
            return;
        }
        if matches!(action, UiAction::FontSize(_) | UiAction::Family(_) | UiAction::Text(_) | UiAction::Align(_)) {
            self.format_text(action);
            return;
        }
        if let UiAction::Tool(t) = action {
            self.tool = t;
            if t != Tool::Select {
                self.selected.clear();
            }
            return;
        }
        match action {
            UiAction::Stroke(c) => self.style.stroke = c,
            UiAction::Background(b) => self.style.background = b,
            UiAction::Fill(f) => self.style.fill = f,
            UiAction::Width(w) => self.style.width = w,
            UiAction::Rough(r) => self.style.roughness = r,
            UiAction::Heads(h) => self.style.heads = h,
            UiAction::Elbow(e) => self.style.elbow = e,
            UiAction::Tool(_)
            | UiAction::Command(_)
            | UiAction::FontSize(_)
            | UiAction::Family(_)
            | UiAction::AddFont
            | UiAction::Arrange(_)
            | UiAction::Layer(_)
            | UiAction::LayerHide(_)
            | UiAction::LayerLock(_)
            | UiAction::LayersPage(_)
            | UiAction::Text(_)
            | UiAction::Align(_) => unreachable!(),
        }
        let ids = if matches!(action, UiAction::Stroke(_)) {
            self.selection_with_labels()
        } else {
            self.selected.clone()
        };
        for id in ids {
            let el = self.get_mut(id).unwrap();
            match action {
                UiAction::Stroke(c) => el.stroke = c,
                UiAction::Background(b) if el.kind.is_box() => el.background = b,
                UiAction::Fill(f) => el.fill = f,
                UiAction::Width(w) => el.stroke_width = w,
                UiAction::Rough(r) => el.roughness = r,
                UiAction::Heads(h) if matches!(el.kind, Kind::Arrow | Kind::Line) => el.heads = h,
                // Straightened out between its ends either way: an elbow's
                // corners are not bends to keep.
                UiAction::Elbow(e) if matches!(el.kind, Kind::Arrow | Kind::Line) && el.elbow != e => {
                    el.elbow = e;
                    let end = *el.points.last().unwrap();
                    el.points = vec![Vector2::new(0.0, 0.0), end];
                }
                _ => {}
            }
            el.version += 1;
        }
        self.commit();
    }

    /// Draw `family`'s texts in `font` from now on (the host's: the
    /// system's fonts, fonts a page fetched).
    // (a window and a page give fonts; the tests some)
    #[allow(dead_code)]
    fn set_face(&mut self, family: Family, font: threers::captions::CaptionFont) {
        self.masters.insert(family, font);
        self.rebuild_pen(family);
        self.faces += 1;
        self.text_rasters.clear();
        // Its texts measure differently now.
        for el in self.elements.iter_mut().filter(|e| e.kind == Kind::Text && e.family == family) {
            el.version += 1;
        }
        self.layout();
    }

    /// Set `family`'s texts in the font of these files (a `.ttf`, and its
    /// italic if it has one apart; a variable font's carries every weight),
    /// kept for exports to carry where its licence allows.
    #[allow(dead_code)]
    fn set_face_files(&mut self, family: Family, upright: &[u8], italic: Option<&[u8]>) -> Result<(), String> {
        let font = threers::captions::CaptionFont::from_family_files(upright, None, italic, italic)
            .map_err(|e| format!("not a font this board can draw ({e:?}); a TrueType font (.ttf) is"))?;
        self.set_face(family, font);
        if embeddable(upright) {
            let italic = italic.filter(|i| embeddable(i)).map(Into::into);
            self.font_files.insert(family, FontFiles { upright: upright.into(), italic, bold: None });
        } else {
            self.font_files.remove(&family);
        }
        Ok(())
    }

    /// A file of standard PDF font `number` (1 to 12, as [`STANDARD_FONTS`]
    /// names them), for PDFs to carry where its licence allows.
    #[allow(dead_code)]
    fn set_standard_face(&mut self, number: usize, bytes: &[u8]) {
        if (1..=12).contains(&number) && embeddable(bytes) {
            self.standard_faces.insert(number, bytes.into());
        }
    }

    /// The file sans is drawn from (a page's: the DejaVu Sans it gives the
    /// board), for exports to carry; it draws as before. A window's sans is
    /// the system's, which they don't.
    #[allow(dead_code)]
    fn set_sans_file(&mut self, bytes: &[u8], bold: Option<&[u8]>) {
        if embeddable(bytes) {
            let bold = bold.filter(|b| embeddable(b)).map(Into::into);
            self.font_files.insert(Family::Sans, FontFiles { upright: bytes.into(), italic: None, bold });
        }
    }

    /// A picture's pixels, decoded once.
    fn picture(&mut self, image: &ImageRef) -> Option<std::sync::Arc<(u32, u32, Vec<u8>)>> {
        if let Some(p) = self.pictures.get(&image.id) {
            return Some(p.clone());
        }
        let p = std::sync::Arc::new(image.decode().ok()?);
        self.pictures.insert(image.id, p.clone());
        Some(p)
    }

    /// Put a picture (a PNG or a JPEG's file) on the board with its middle at
    /// `at`: at its own size, but no more than 480 points across, selected.
    #[allow(dead_code)]
    fn add_image(&mut self, bytes: &[u8], at: Vector2) -> Result<u64, String> {
        let image = ImageRef::new(bytes);
        let (w, h, _) = *self.picture(&image).ok_or("not a picture this board can show (a PNG or a JPEG is)")?;
        let fit = (480.0 / w.max(h) as f32).min(1.0 / self.view.sf.max(1.0));
        let (bw, bh) = ((w as f32 * fit).max(8.0), (h as f32 * fit).max(8.0));
        let mut el = self.new_element(Kind::Image, self.snap(at - Vector2::new(bw * 0.5, bh * 0.5)));
        (el.w, el.h, el.background, el.image) = (bw, bh, None, Some(image));
        let id = self.add(el);
        self.selected = vec![id];
        self.tool = Tool::Select;
        self.commit();
        Ok(id)
    }

    /// A file dropped (or pasted) at `screen`: a board — its file, or a PNG,
    /// SVG or PDF this exported — opens; a picture goes on the board there.
    #[allow(dead_code)]
    fn drop_file(&mut self, name: &str, bytes: &[u8], screen: Vector2) -> Result<(), String> {
        let lower = name.to_lowercase();
        let a_board = lower.ends_with(".board")
            || lower.ends_with(".svg")
            || lower.ends_with(".pdf")
            || (bytes.starts_with(b"\x89PNG") && png_text(bytes, PNG_KEY).is_some());
        if a_board {
            let elements = load_bytes(name, bytes)?;
            self.set_elements(elements);
            self.centre_on_content();
            self.say(format!("opened {name}"));
            return Ok(());
        }
        let at = self.view.to_board(screen);
        self.add_image(bytes, at).map(|_| ())
    }

    /// An uploaded font, by its name: a family of its own from now on, in
    /// the Font row, and with `apply`, the font of the text being typed or
    /// selected and of texts to come.
    #[allow(dead_code)]
    fn add_font(&mut self, name: &str, bytes: &[u8], apply: bool) -> Result<Family, String> {
        let family = custom_family(name);
        self.set_face_files(family, bytes, None)?;
        if apply {
            self.format_text(UiAction::Family(family));
            self.say(format!("font {} added", family.label()));
        }
        Ok(family)
    }

    /// The CJK fonts given, in the order they are fallen back to: the
    /// board's choice for Chinese characters first.
    fn cjk_order(&self) -> Vec<Cjk> {
        std::iter::once(self.han)
            .chain(CJKS.into_iter().filter(|&c| c != self.han))
            .filter(|c| self.cjk.contains_key(c))
            .collect()
    }

    /// The fonts given as files that `texts` are set in and an export may
    /// carry, each once, in order.
    fn embedded_fonts(&self, texts: &[Element]) -> Vec<(Family, FontFiles)> {
        let mut out: Vec<(Family, FontFiles)> = Vec::new();
        for el in texts.iter().filter(|e| e.kind == Kind::Text) {
            if out.iter().any(|(f, _)| *f == el.family) {
                continue;
            }
            if let Some(files) = self.font_files.get(&el.family) {
                out.push((el.family, files.clone()));
            }
        }
        out
    }

    /// The fonts the Font row offers: the board's four, then those uploaded.
    fn font_choices(&self) -> Vec<Family> {
        let mut custom: Vec<Family> = self.pens.keys().copied().filter(|f| matches!(f, Family::Custom(_))).collect();
        custom.sort_by_key(|f| match f {
            Family::Custom(i) => *i,
            _ => 0,
        });
        FAMILIES.into_iter().chain(custom).collect()
    }

    /// `family`'s pen made again: its font as given (the UI's for sans),
    /// falling back to the CJK fonts given, the board's choice for Chinese
    /// characters first.
    fn rebuild_pen(&mut self, family: Family) {
        let base = match self.masters.get(&family) {
            Some(m) => m.styled(400, false),
            None if family == Family::Sans => Some(threers::captions::CaptionFont::ui()),
            None => None,
        };
        let Some(mut font) = base else { return };
        let order = std::iter::once(self.han).chain(CJKS.into_iter().filter(|&c| c != self.han));
        for c in order {
            if let Some(fallback) = self.cjk.get(&c).and_then(|(f, _)| f.styled(400, false)) {
                font = font.with_fallback(fallback);
            }
        }
        let mut overlay = Overlay::new(1, 1);
        overlay.set_font(font);
        self.pens.insert(family, Pen::new(overlay));
    }

    /// Every pen made again, and every text drawn and measured again.
    fn rebuild_pens(&mut self) {
        let families: Vec<Family> = self.masters.keys().copied().chain([Family::Sans]).collect();
        for f in families {
            self.rebuild_pen(f);
        }
        self.faces += 1;
        self.text_rasters.clear();
        for el in self.elements.iter_mut().filter(|e| e.kind == Kind::Text) {
            el.version += 1;
        }
        self.layout();
    }

    /// Katagami's CJK companion `cjk`, from its file: every family falls
    /// back to it from now on, and exports carry it where it is used.
    #[allow(dead_code)]
    fn set_cjk(&mut self, cjk: Cjk, bytes: &[u8]) -> Result<(), String> {
        let font = threers::captions::CaptionFont::from_family_files(bytes, None, None, None)
            .map_err(|e| format!("not a font this board can draw ({e:?})"))?;
        self.cjk.insert(cjk, (font, bytes.into()));
        self.rebuild_pens();
        Ok(())
    }

    /// Which forms Chinese characters take (which CJK font they come from).
    #[allow(dead_code)]
    fn set_han(&mut self, han: Cjk) {
        if self.han != han {
            self.han = han;
            self.rebuild_pens();
        }
    }

    /// The CJK fonts the board's texts need that it has not been given: for
    /// a host to fetch.
    #[allow(dead_code)]
    fn wanted_cjk(&self) -> Vec<Cjk> {
        let mut out: Vec<Cjk> = Vec::new();
        for el in self.elements.iter().filter(|e| !e.deleted && e.kind == Kind::Text) {
            for c in cjk_needs(&el.text, self.han) {
                if !out.contains(&c) && !self.cjk.contains_key(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Whether `family` has been given a font (sans always has one).
    #[allow(dead_code)]
    fn has_face(&self, family: Family) -> bool {
        family == Family::Sans || self.pens.contains_key(&family)
    }

    /// The families some italic text is set in: a host that fetches italics
    /// apart gets them for these, and only these.
    #[allow(dead_code)]
    fn italic_families(&self) -> Vec<Family> {
        let mut out: Vec<Family> = self
            .elements
            .iter()
            .filter(|e| !e.deleted && e.kind == Kind::Text && e.italic)
            .map(|e| e.family)
            .collect();
        out.sort_by_key(|f| f.name());
        out.dedup();
        out
    }

    /// The families the board's texts (and the next text) are set in that
    /// have no font yet: for a host to fetch.
    #[allow(dead_code)]
    fn wanted_faces(&self) -> Vec<Family> {
        let mut out: Vec<Family> = self
            .elements
            .iter()
            .filter(|e| !e.deleted && e.kind == Kind::Text)
            .map(|e| e.family)
            .chain([self.style.family])
            .filter(|&f| !self.has_face(f))
            .collect();
        out.sort_by_key(|f| f.name());
        out.dedup();
        out
    }

    fn dark(&self) -> bool {
        match self.theme {
            Theme::System => self.system_dark,
            Theme::Light => false,
            Theme::Dark => true,
        }
    }

    fn palette(&self) -> &'static Palette {
        if self.dark() { &DARK } else { &LIGHT }
    }

    /// Laid out for a phone: too narrow or too short for the wide layout.
    fn compact(&self) -> bool {
        let u = self.view.sf;
        (self.size.0 as f32) < COMPACT_WIDTH * u || (self.size.1 as f32) < COMPACT_HEIGHT * u
    }

    /// Where the buttons and panels are. Wide: the tools along the top, the
    /// style panel down the left, the menu top-left and undo top-right.
    /// Compact: the tools along the bottom, menu and undo top-left, and the
    /// style panel a sheet above the tools, opened by a button top-right.
    /// A size, an emphasis turned over, or an alignment, for the texts it
    /// applies to and the texts to come.
    fn format_text(&mut self, action: UiAction) {
        let current = self.current();
        let targets = self.text_targets();
        let flip = |flag: TextFlag| match flag {
            TextFlag::Bold => !current.bold,
            TextFlag::Italic => !current.italic,
            TextFlag::Underline => !current.underline,
        };
        match action {
            UiAction::FontSize(f) => self.style.font_size = f,
            UiAction::Family(f) => self.style.family = f,
            UiAction::Text(flag) => match flag {
                TextFlag::Bold => self.style.bold = flip(flag),
                TextFlag::Italic => self.style.italic = flip(flag),
                TextFlag::Underline => self.style.underline = flip(flag),
            },
            // (labels keep their own: a new label starts centred)
            UiAction::Align(a) => self.style.align = a,
            _ => return,
        }
        for id in targets {
            let Some(el) = self.get_mut(id) else { continue };
            match action {
                UiAction::FontSize(f) => el.font_size = f,
                UiAction::Family(f) => el.family = f,
                UiAction::Text(flag) => el.set_flag(flag, flip(flag)),
                UiAction::Align(a) => el.align = a,
                _ => {}
            }
            el.version += 1;
        }
        if self.editing.is_some() {
            self.layout();
        } else {
            self.commit();
        }
    }

    fn ui_layout(&self) -> UiLayout {
        let u = self.view.sf;
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        let compact = self.compact();
        let (gap, pad) = (4.0 * u, 6.0 * u);
        let margin = if compact { 8.0 * u } else { 12.0 * u };
        let n = TOOLS.len() as f32;
        let button = if compact {
            ((sw - 2.0 * margin - 2.0 * pad - (n - 1.0) * gap) / n).clamp(28.0 * u, 44.0 * u)
        } else {
            36.0 * u
        };
        let bar_w = n * button + (n - 1.0) * gap + 2.0 * pad;
        let bar_h = button + 2.0 * pad;
        let bar_y = if compact { sh - margin - bar_h } else { 12.0 * u };
        let bar = [(sw - bar_w) * 0.5, bar_y, bar_w, bar_h];
        let mut items: Vec<UiItem> = TOOLS
            .iter()
            .enumerate()
            .map(|(i, (tool, _))| UiItem {
                rect: [bar[0] + pad + i as f32 * (button + gap), bar[1] + pad, button, button],
                action: UiAction::Tool(*tool),
            })
            .collect();
        let mut panels = vec![bar];

        // A row of buttons in a panel of its own, from `x` (its right edge if
        // `right`) at the top.
        let group = |items: &mut Vec<UiItem>, x: f32, right: bool, commands: &[Command]| -> [f32; 4] {
            let k = commands.len() as f32;
            let w = k * button + (k - 1.0) * gap + 2.0 * pad;
            let x0 = if right { x - w } else { x };
            for (i, &c) in commands.iter().enumerate() {
                items.push(UiItem {
                    rect: [x0 + pad + i as f32 * (button + gap), margin + pad, button, button],
                    action: UiAction::Command(c),
                });
            }
            [x0, margin, w, bar_h]
        };
        let selection: &[Command] = if self.selected.is_empty() {
            &[]
        } else {
            &[Command::Duplicate, Command::Delete]
        };
        let left: Vec<Command> = if compact {
            vec![Command::Menu, Command::Undo, Command::Redo]
        } else {
            vec![Command::Menu, Command::Layers]
        };
        let mut right: Vec<Command> = if compact { Vec::new() } else { vec![Command::Undo, Command::Redo] };
        right.extend_from_slice(selection);
        if compact {
            right.push(Command::Style);
        }
        let menu_button = group(&mut items, margin, false, &left);
        panels.push(menu_button);
        if !right.is_empty() {
            panels.push(group(&mut items, sw - margin, true, &right));
        }

        let mut labels = Vec::new();
        if self.menu_open {
            let (inset, w) = (6.0 * u, 200.0 * u);
            let top = menu_button[1] + menu_button[3] + 6.0 * u;
            // Rows a finger can take, but no taller than the screen has room
            // for (a phone on its side): down to 30 points.
            // (room for the commands and the three settings below them, each a
            // label and a row of buttons 0.9 of a row high)
            // (Layers is a row on a phone; a button beside this one elsewhere)
            let n = if self.can_open { 11.0 } else { 8.0 } + if compact { 1.0 } else { 0.0 };
            let room = sh - margin - bar_h - 8.0 * u - top - 2.0 * inset;
            // One column of commands with the settings below them; else, too
            // short for that (a phone on its side), the commands in two
            // columns and the settings in a third, where it is wide enough.
            let one = ((room - 3.0 * 26.0 * u) / (n + 2.7)).clamp(24.0 * u, 44.0 * u);
            let fits_one = n * one + 3.0 * (26.0 * u + one * 0.9) <= room;
            let split = compact && !fits_one && margin + 3.0 * w <= sw - margin;
            let row_h = if !compact {
                34.0 * u
            } else if split {
                (room / (n / 2.0).ceil()).clamp(24.0 * u, 44.0 * u)
            } else {
                one
            };
            let per_column = if split { (n / 2.0).ceil() as usize } else { usize::MAX };
            let mut y = top + inset;
            let mut x = margin;
            let mut commands_end: f32 = 0.0;
            // (on a phone, the only way to copy and paste the board's things)
            let rows = [
                Command::Layers,
                Command::SelectAll,
                Command::Copy,
                Command::Cut,
                Command::Paste,
                Command::Open,
                Command::InsertImage,
                Command::Save,
                Command::ExportPng,
                Command::ExportSvg,
                Command::ExportPdf,
                Command::UploadFont,
            ];
            let picked = |c: Command| {
                (c != Command::Layers || compact)
                    && (!matches!(c, Command::Open | Command::UploadFont | Command::InsertImage) || self.can_open)
            };
            for (i, c) in rows.into_iter().filter(|&c| picked(c)).enumerate() {
                if i > 0 && i % per_column == 0 {
                    commands_end = commands_end.max(y);
                    x += w;
                    y = top + inset;
                }
                items.push(UiItem {
                    rect: [x + inset, y, w - 2.0 * inset, row_h],
                    action: UiAction::Command(c),
                });
                y += row_h;
            }
            commands_end = commands_end.max(y);
            // The settings below the commands, or beside them where the
            // screen is too short for both.
            let settings_h = 3.0 * (26.0 * u + row_h * 0.9);
            let bottom = sh - margin - bar_h - 8.0 * u;
            if split || (compact && y + settings_h + inset > bottom && x + 2.0 * w <= sw - margin) {
                x += w;
                y = top + inset;
            }
            // Theme: a label and three buttons side by side.
            labels.push((x + inset + 10.0 * u, y + 8.0 * u, "Theme"));
            y += 26.0 * u;
            let seg = (w - 2.0 * inset - 2.0 * gap) / 3.0;
            for (i, t) in Theme::ALL.into_iter().enumerate() {
                items.push(UiItem {
                    rect: [x + inset + i as f32 * (seg + gap), y, seg, row_h * 0.9],
                    action: UiAction::Command(Command::Theme(t)),
                });
            }
            y += row_h * 0.9;
            // Chinese characters: in which of the four languages' forms.
            labels.push((x + inset + 10.0 * u, y + 8.0 * u, "Chinese characters"));
            y += 26.0 * u;
            let seg = (w - 2.0 * inset - 3.0 * gap) / 4.0;
            for (i, c) in CJKS.into_iter().enumerate() {
                items.push(UiItem {
                    rect: [x + inset + i as f32 * (seg + gap), y, seg, row_h * 0.9],
                    action: UiAction::Command(Command::Han(c)),
                });
            }
            y += row_h * 0.9;
            // Snapping: to the grid, and to angles, each on or off.
            labels.push((x + inset + 10.0 * u, y + 8.0 * u, "Snap"));
            y += 26.0 * u;
            let seg = (w - 2.0 * inset - gap) / 2.0;
            for (i, c) in [Command::Grid, Command::Angles].into_iter().enumerate() {
                items.push(UiItem {
                    rect: [x + inset + i as f32 * (seg + gap), y, seg, row_h * 0.9],
                    action: UiAction::Command(c),
                });
            }
            y += row_h * 0.9;
            let end = y.max(commands_end);
            panels.push([margin, top, x + w - margin, end + inset - top]);
        } else if !compact || self.style_open {
            let mut rows: Vec<(&str, Vec<UiAction>)> = vec![
                ("Stroke", STROKES.iter().map(|&c| UiAction::Stroke(c)).collect()),
                ("Background", BACKGROUNDS.iter().map(|&b| UiAction::Background(b)).collect()),
                ("Fill", FILLS.iter().map(|&f| UiAction::Fill(f)).collect()),
                ("Stroke width", WIDTHS.iter().map(|&w| UiAction::Width(w)).collect()),
                ("Roughness", ROUGHNESS.iter().map(|&r| UiAction::Rough(r)).collect()),
            ];
            if !self.selected.is_empty() {
                // What a keyboard does to the selection, for a finger too.
                let mut acts = Vec::new();
                if self.touch {
                    acts.push(Command::Several);
                }
                acts.push(Command::SelectAll);
                if self.units().len() > 1 {
                    acts.push(Command::Group);
                }
                if self.selected.iter().any(|&id| self.get(id).is_some_and(|e| e.group.is_some())) {
                    acts.push(Command::Ungroup);
                }
                acts.extend([Command::Front, Command::Back]);
                rows.push(("Selection", acts.into_iter().map(UiAction::Command).collect()));
            }
            if self.units().len() > 1 {
                rows.push(("Arrange", ARRANGES.iter().map(|&a| UiAction::Arrange(a)).collect()));
            }
            if self.text_apply() {
                let mut fonts: Vec<UiAction> = self.font_choices().into_iter().map(UiAction::Family).collect();
                if self.can_open {
                    fonts.push(UiAction::AddFont);
                }
                rows.push(("Font", fonts));
                rows.push(("Katagami", KATAGAMI.iter().map(|&f| UiAction::Family(f)).collect()));
                rows.push(("Font size", FONT_SIZES.iter().map(|&f| UiAction::FontSize(f)).collect()));
                rows.push(("Text", TEXT_FLAGS.iter().map(|&f| UiAction::Text(f)).collect()));
                rows.push(("Align", ALIGNS.iter().map(|&a| UiAction::Align(a)).collect()));
            }
            if self.heads_apply() {
                rows.push(("Arrow type", vec![UiAction::Elbow(false), UiAction::Elbow(true)]));
                rows.push(("Arrowheads", HEADS.iter().map(|&h| UiAction::Heads(h)).collect()));
            }
            if compact {
                // A sheet above the tools, each row's label beside its
                // swatches, on as few lines as fit across; in two or three
                // columns of rows where one is too tall (a phone on its side).
                let (inset, colgap) = (10.0 * u, 14.0 * u);
                let room_h = bar[1] - 8.0 * u - (margin + bar_h + 8.0 * u);
                let room_w = sw - 2.0 * margin;
                let longest = rows.iter().map(|(_, a)| a.len()).max().unwrap_or(1);
                let plan = |cols: usize, (swatch, sgap, label_w): (f32, f32, f32)| {
                    let col_w = (room_w - 2.0 * inset - (cols - 1) as f32 * colgap) / cols as f32;
                    let fit = ((col_w - label_w + sgap) / (swatch + sgap)).floor().max(1.0) as usize;
                    // Split evenly: ten in two fives, not seven and three.
                    let per_line = longest.div_ceil(longest.div_ceil(fit.clamp(3, 10)));
                    let lines: Vec<usize> = rows.iter().map(|(_, a)| a.len().div_ceil(per_line)).collect();
                    // Rows down each column in turn, about as many lines in each.
                    let target = lines.iter().sum::<usize>().div_ceil(cols);
                    let mut column = vec![0usize; rows.len()];
                    let (mut c, mut filled) = (0, 0);
                    for (i, &n) in lines.iter().enumerate() {
                        if filled > 0 && filled + n > target && c + 1 < cols {
                            c += 1;
                            filled = 0;
                        }
                        column[i] = c;
                        filled += n;
                    }
                    let tallest = (0..cols)
                        .map(|c| lines.iter().zip(&column).filter(|&(_, &k)| k == c).map(|(n, _)| n).sum::<usize>())
                        .max()
                        .unwrap_or(1) as f32;
                    let h = 2.0 * inset + tallest * swatch + (tallest - 1.0) * sgap;
                    let widest = rows.iter().map(|(_, a)| a.len().min(per_line)).max().unwrap_or(1) as f32;
                    let col_w = label_w + widest * swatch + (widest - 1.0) * sgap;
                    let w = 2.0 * inset + cols as f32 * col_w + (cols - 1) as f32 * colgap;
                    (per_line, column, h, w, col_w)
                };
                // Full size if it fits, in as few columns as it can; else
                // smaller swatches (a small phone).
                let sizes = [
                    (30.0 * u, 6.0 * u, 88.0 * u),
                    (26.0 * u, 5.0 * u, 78.0 * u),
                    (22.0 * u, 4.0 * u, 70.0 * u),
                    (20.0 * u, 3.0 * u, 64.0 * u),
                ];
                let choice = sizes
                    .iter()
                    .flat_map(|&size| (1..=3).map(move |cols| (cols, size)))
                    .map(|(cols, size)| (cols, size, plan(cols, size)))
                    .find(|(_, _, (_, _, h, w, _))| *h <= room_h && *w <= room_w);
                let (cols, (swatch, sgap, label_w), (per_line, column, h, w, col_w)) =
                    choice.unwrap_or_else(|| (1, sizes[3], plan(1, sizes[3])));
                let (px, top) = ((sw - w) * 0.5, bar[1] - 8.0 * u - h);
                let mut ys = vec![top + inset; cols];
                for ((label, actions), &c) in rows.into_iter().zip(&column) {
                    let (x, y) = (px + inset + c as f32 * (col_w + colgap), ys[c]);
                    labels.push((x, y + swatch * 0.5 - 8.0 * u, label));
                    let n = actions.len();
                    for (i, action) in actions.into_iter().enumerate() {
                        let (line, col) = (i / per_line, i % per_line);
                        items.push(UiItem {
                            rect: [
                                x + label_w + col as f32 * (swatch + sgap),
                                y + line as f32 * (swatch + sgap),
                                swatch,
                                swatch,
                            ],
                            action,
                        });
                    }
                    ys[c] += n.div_ceil(per_line) as f32 * (swatch + sgap);
                }
                panels.push([px, top, w, h]);
            } else {
                let (swatch, sgap, inset, per_line) = (26.0 * u, 6.0 * u, 12.0 * u, 5);
                let panel_w = 2.0 * inset + 5.0 * swatch + 4.0 * sgap;
                let (mut px, mut y) = (12.0 * u, bar[1] + bar[3] + 12.0 * u);
                let top = y;
                y += inset;
                // (a second column where the window is too short for one)
                let (mut columns, mut lowest) = (1.0, y);
                for (label, actions) in rows {
                    let n = actions.len();
                    let lines = n.div_ceil(per_line) as f32;
                    let row_h = 18.0 * u + lines * swatch + (lines - 1.0) * sgap + 12.0 * u;
                    if y > top + inset && y + row_h + inset > sh - 12.0 * u {
                        columns += 1.0;
                        px += panel_w;
                        y = top + inset;
                    }
                    labels.push((px + inset, y, label));
                    y += 18.0 * u;
                    for (i, action) in actions.into_iter().enumerate() {
                        let (line, col) = (i / per_line, i % per_line);
                        items.push(UiItem {
                            rect: [
                                px + inset + col as f32 * (swatch + sgap),
                                y + line as f32 * (swatch + sgap),
                                swatch,
                                swatch,
                            ],
                            action,
                        });
                    }
                    y += lines * swatch + (lines - 1.0) * sgap + 12.0 * u;
                    lowest = lowest.max(y);
                }
                panels.push([12.0 * u, top, panel_w * columns, lowest - top]);
            }
        }
        if self.layers_open && !self.menu_open {
            // The layers: a list down the right (a phone's, across under the
            // bars), the front first, paged where it is longer than fits.
            let (inset, row_h) = (6.0 * u, if compact { 40.0 * u } else { 30.0 * u });
            let top = margin + bar_h + 8.0 * u;
            let bottom = if compact { bar[1] - 8.0 * u } else { sh - margin };
            let w = if compact { sw - 2.0 * margin } else { 260.0 * u };
            let x = sw - margin - w;
            let ids = self.layer_ids();
            let fit = (((bottom - top - 2.0 * inset) / row_h).floor() as usize).max(2);
            let paged = ids.len() > fit;
            let shown = if paged { fit - 1 } else { ids.len() };
            let from = self.layers_from.min(ids.len().saturating_sub(1));
            let rows = ids.len().saturating_sub(from).min(shown).max(1);
            let mut y = top + inset;
            // (each row its name, then its eye and padlock)
            let toggle = row_h;
            for &id in ids.iter().skip(from).take(shown) {
                let name_w = w - 2.0 * inset - 2.0 * toggle;
                items.push(UiItem { rect: [x + inset, y, name_w, row_h], action: UiAction::Layer(id) });
                items.push(UiItem { rect: [x + inset + name_w, y, toggle, row_h], action: UiAction::LayerHide(id) });
                items.push(UiItem { rect: [x + inset + name_w + toggle, y, toggle, row_h], action: UiAction::LayerLock(id) });
                y += row_h;
            }
            if ids.is_empty() {
                labels.push((x + inset + 10.0 * u, y + row_h * 0.5 - 8.0 * u, "Nothing on the board"));
            }
            let mut h = 2.0 * inset + rows as f32 * row_h;
            if paged {
                let half = (w - 2.0 * inset - gap) * 0.5;
                items.push(UiItem { rect: [x + inset, y, half, row_h], action: UiAction::LayersPage(false) });
                items.push(UiItem { rect: [x + inset + half + gap, y, half, row_h], action: UiAction::LayersPage(true) });
                h += row_h;
            }
            panels.push([x, top, w, h]);
        }
        UiLayout { items, panels, labels }
    }

    /// How many layers the panel shows at once.
    fn layers_shown(&self) -> usize {
        self.ui_layout().items.iter().filter(|i| matches!(i.action, UiAction::Layer(_))).count()
    }

    // -- files -------------------------------------------------------------

    fn save(&mut self) {
        let text = save_text(&self.elements);
        self.outbox.push((self.name.clone(), text.into_bytes()));
    }

    /// The board's file name with another extension.
    fn export_name(&self, extension: &str) -> String {
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |(stem, _)| stem);
        format!("{stem}.{extension}")
    }

    fn export_with(&mut self, extension: &str, render: fn(&mut App) -> Option<Vec<u8>>) {
        let name = self.export_name(extension);
        match render(self) {
            None => self.say("nothing to export".into()),
            Some(bytes) => self.outbox.push((name, bytes)),
        }
    }

    fn export(&mut self) {
        self.export_with("png", App::render_png);
    }

    fn export_svg(&mut self) {
        self.export_with("svg", |app| app.render_svg().map(String::into_bytes));
    }

    fn export_pdf(&mut self) {
        self.export_with("pdf", App::render_pdf);
    }

    /// What an export draws: the live elements, the board point at the
    /// picture's top-left, and its size in board units.
    fn export_frame(&self) -> Option<(Vec<Element>, Vector2, Vector2)> {
        let live: Vec<Element> = self.elements.iter().filter(|e| !e.deleted && !e.hidden).cloned().collect();
        if live.is_empty() {
            return None;
        }
        let mut lo = Vector2::new(f32::MAX, f32::MAX);
        let mut hi = Vector2::new(f32::MIN, f32::MIN);
        for el in &live {
            let (a, b) = el.bounds();
            lo = Vector2::new(lo.x.min(a.x), lo.y.min(a.y));
            hi = Vector2::new(hi.x.max(b.x), hi.y.max(b.y));
        }
        let pad = 32.0;
        let span = (hi - lo) + Vector2::new(2.0 * pad, 2.0 * pad);
        Some((live, lo - Vector2::new(pad, pad), span))
    }

    /// The board at 2x on paper, with the board itself inside.
    fn render_png(&mut self) -> Option<Vec<u8>> {
        let (live, corner, span) = self.export_frame()?;
        let widest_text = live.iter().filter(|e| e.kind == Kind::Text).map(|e| e.w).fold(0.0, f32::max);
        let mut scale = 2.0f32;
        scale = scale.min(8192.0 / span.x.max(span.y));
        // The type wraps lines wider than 80% of the canvas: keep it from
        // wrapping by giving the canvas room.
        let width = (span.x * scale).max(widest_text * scale / 0.75).ceil() as u32;
        let height = (span.y * scale).ceil() as u32;
        let mut ov = Overlay::new(width, height);
        ov.no_stroke();
        ov.fill(color(PAPER));
        ov.rect(0.0, 0.0, width as f32, height as f32);
        for el in &live {
            let origin = (el.origin() - corner) * scale;
            if el.kind == Kind::Image {
                let Some(picture) = el.image.as_ref().and_then(|i| self.picture(i)) else { continue };
                let mut once = HashMap::new();
                if let Some(r) = picture_raster_for(&mut once, el, &picture, scale) {
                    let at = origin + r.lo * scale;
                    ov.image(at.x.round(), at.y.round(), r.width as f32, r.height as f32, &r.rgba, r.width, r.height, 1.0, None);
                }
                continue;
            }
            if el.kind == Kind::Text {
                if el.container.is_some_and(|c| live.iter().any(|p| p.id == c && p.kind.is_path())) {
                    let [x, y, w, h] = label_patch(el, origin, scale);
                    ov.no_stroke();
                    ov.fill(color(PAPER));
                    ov.rounded_rect(x, y, w, h, 4.0 * scale);
                }
                let mut once = HashMap::new();
                match text_raster_for(&mut once, &mut self.pens, el, scale, false, self.faces, el.angle) {
                    Some(r) => {
                        let at = origin + r.lo * scale;
                        ov.image(at.x.round(), at.y.round(), r.width as f32, r.height as f32, &r.rgba, r.width, r.height, 1.0, None);
                    }
                    None => paint_text(&mut ov, el, origin, scale, false, BASELINE),
                }
            } else {
                let shape = shape_for(&mut self.shapes, el);
                paint_shape(&mut ov, el, shape, origin, scale, false);
            }
        }
        let png = encode_png(width, height, ov.pixels());
        Some(png_with_text(&png, PNG_KEY, &save_text(&live)))
    }

    /// The board as SVG, a board unit to the pixel, the same strokes as on
    /// screen, with the board itself in its metadata.
    fn render_svg(&mut self) -> Option<String> {
        let (live, corner, span) = self.export_frame()?;
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n\
             <metadata id=\"{PNG_KEY}\">{}</metadata>\n\
             <rect width=\"100%\" height=\"100%\" fill=\"#{PAPER:06x}\"/>\n",
            xml_escape(&save_text(&live)),
            w = span.x.ceil(),
            h = span.y.ceil(),
        );
        // The fonts given as files go in, so it shows in them anywhere: by
        // the first name its texts give (Lora for serif, an upload's own),
        // one face for each file and weight its texts use, each cut to the
        // characters those texts hold and set at that weight (regular, or
        // bold where the font has a weight axis; a font without one is
        // made bold by the reader).
        // (each: its family name, style and weight, its file, the text it draws)
        type Face = (String, &'static str, f32, std::sync::Arc<[u8]>, String);
        let mut faces: Vec<Face> = Vec::new();
        for el in live.iter().filter(|e| e.kind == Kind::Text) {
            let Some((_, files)) = self.embedded_fonts(std::slice::from_ref(el)).into_iter().next() else { continue };
            let (file, file_weight, slant, stroke) = pick_file(&files, el);
            let style = if el.italic && !slant { "italic" } else { "normal" };
            // (its weight as the reader is to take it: a bold file is bold)
            let weight = if el.bold && !stroke { 700.0 } else { 400.0 };
            let _ = file_weight;
            let css = el.family.css();
            let name = css.split(',').next().unwrap_or("").trim().to_string();
            match faces.iter_mut().find(|f| f.0 == name && f.1 == style && f.2 == weight) {
                Some(face) => face.4.push_str(&el.text),
                None => faces.push((name, style, weight, file, el.text.clone())),
            }
        }
        // The CJK fonts its texts fall back to, likewise, at each weight: all
        // given, in the order the screen falls back through them (each cut to
        // what it has of those texts' characters).
        let cjk = self.cjk_order();
        for el in live.iter().filter(|e| e.kind == Kind::Text && !cjk_needs(&e.text, self.han).is_empty()) {
            let weight = if el.bold { 700.0 } else { 400.0 };
            for c in &cjk {
                let name = c.family().to_string();
                match faces.iter_mut().find(|f| f.0 == name && f.2 == weight) {
                    Some(face) => face.4.push_str(&el.text),
                    None => faces.push((name, "normal", weight, self.cjk[c].1.clone(), el.text.clone())),
                }
            }
        }
        if !faces.is_empty() {
            out += "<defs><style>\n";
            for (name, style, weight, file, text) in &faces {
                out += &format!(
                    "@font-face {{ font-family: \"{name}\"; font-style: {style}; font-weight: {weight}; \
                     src: url(data:font/ttf;base64,{}) format(\"truetype\"); }}\n",
                    base64(&export_font(file, *weight, text.chars()))
                );
            }
            out += "</style></defs>\n";
        }
        let path = |lines: &[Vec<Vector2>], origin: Vector2, close: bool| -> String {
            let mut d = String::new();
            for line in lines.iter().filter(|l| !l.is_empty()) {
                for (i, p) in line.iter().enumerate() {
                    let q = origin + *p;
                    d += &format!("{}{:.2} {:.2}", if i == 0 { "M" } else { " L" }, q.x, q.y);
                }
                d += if close { "Z" } else { " " };
            }
            d
        };
        for el in &live {
            let origin = el.origin() - corner;
            if el.kind == Kind::Text {
                if el.container.is_some_and(|c| live.iter().any(|p| p.id == c && p.kind.is_path())) {
                    let [x, y, w, h] = label_patch(el, origin, 1.0);
                    out += &format!("<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"4\" fill=\"#{PAPER:06x}\"/>\n");
                }
                // Each line set where it is drawn, by its anchor: its start,
                // middle or end, as the text is aligned.
                let (anchor, across) = match el.align {
                    Align::Left => ("start", 0.0),
                    Align::Center => ("middle", 0.5),
                    Align::Right => ("end", 1.0),
                };
                let style = format!(
                    "{}{}{}",
                    if el.bold { " font-weight=\"bold\"" } else { "" },
                    if el.italic { " font-style=\"italic\"" } else { "" },
                    if el.underline { " text-decoration=\"underline\"" } else { "" },
                );
                let baseline = baseline_for(&mut self.pens, el.family);
                for (i, line) in el.text.split('\n').enumerate().filter(|(_, l)| !l.is_empty()) {
                    let y = origin.y + (i as f32 * LINE + baseline) * el.font_size;
                    out += &format!(
                        "<text x=\"{:.2}\" y=\"{y:.2}\"{} text-anchor=\"{anchor}\" font-family=\"{}\" font-size=\"{}\"{style} fill=\"#{:06x}\" xml:space=\"preserve\">{}</text>\n",
                        origin.x + el.w * across,
                        // Turned about the middle of its box.
                        if el.angle != 0.0 {
                            let c = el.pivot() - corner;
                            format!(" transform=\"rotate({:.3} {:.2} {:.2})\"", el.angle.to_degrees(), c.x, c.y)
                        } else {
                            String::new()
                        },
                        css_with_cjk(&el.family.css(), &cjk, &if cjk_needs(&el.text, self.han).is_empty() { Vec::new() } else { cjk.clone() }),
                        el.font_size,
                        el.stroke,
                        xml_escape(line),
                    );
                }
                continue;
            }
            if let Some(image) = el.image.as_ref().filter(|_| el.kind == Kind::Image) {
                // The picture's own file, in its box, turned as it is.
                let mime = if image.is_jpeg() { "image/jpeg" } else { "image/png" };
                let turned = if el.angle != 0.0 {
                    let c = el.pivot() - corner;
                    format!(" transform=\"rotate({:.3} {:.2} {:.2})\"", el.angle.to_degrees(), c.x, c.y)
                } else {
                    String::new()
                };
                out += &format!(
                    "<image x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\"{turned} preserveAspectRatio=\"none\" href=\"data:{mime};base64,{}\"/>\n",
                    origin.x,
                    origin.y,
                    el.w,
                    el.h,
                    base64(&image.bytes)
                );
                continue;
            }
            let shape = shape_for(&mut self.shapes, el);
            if let Some(bg) = el.background {
                if !shape.fills.is_empty() {
                    out += &format!("<path d=\"{}\" fill=\"#{bg:06x}\"/>\n", path(&shape.fills, origin, true));
                }
                if !shape.hatch.is_empty() {
                    out += &format!(
                        "<path d=\"{}\" fill=\"none\" stroke=\"#{bg:06x}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>\n",
                        path(&shape.hatch, origin, false),
                        shape.hatch_weight,
                    );
                }
            }
            if !shape.ink.is_empty() {
                out += &format!("<path d=\"{}\" fill=\"#{:06x}\"/>\n", path(&shape.ink, origin, true), el.stroke);
            }
            if !shape.strokes.is_empty() {
                out += &format!(
                    "<path d=\"{}\" fill=\"none\" stroke=\"#{:06x}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n",
                    path(&shape.strokes, origin, false),
                    el.stroke,
                    outline_weight(el),
                );
            }
            // A pencil stroke, a stretch at a time at its width there.
            if !shape.brush.is_empty() {
                out += &format!("<g stroke=\"#{:06x}\" stroke-linecap=\"round\">", el.stroke);
                for w in shape.brush.windows(2) {
                    let (a, b) = (origin + w[0].0, origin + w[1].0);
                    out += &format!(
                        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke-width=\"{:.2}\"/>",
                        a.x, a.y, b.x, b.y, w[0].1 + w[1].1
                    );
                }
                out += "</g>\n";
            }
        }
        out += "</svg>\n";
        Some(out)
    }

    /// The board as a one-page PDF, a board unit to the point, in vector,
    /// its text in Helvetica. The board itself rides along in comments.
    fn render_pdf(&mut self) -> Option<Vec<u8>> {
        let (live, corner, span) = self.export_frame()?;
        let (w, h) = (span.x.ceil(), span.y.ceil());
        // The fonts given as files go in, as /F13 on, after the twelve
        // standard ones: one for each file and weight its texts are drawn
        // in (a family's upright or italic file; regular, or bold where the
        // font has a weight axis), made as the texts need them, with the
        // characters each draws — and the CJK fonts the texts fall back to,
        // likewise, drawn by glyph number.
        // (every one given, in the order the screen falls back through them:
        // a character one lacks comes from the next, as there; one that draws
        // nothing here is not carried)
        let cjk_files: Vec<(Cjk, std::sync::Arc<[u8]>)> =
            self.cjk_order().into_iter().map(|c| (c, self.cjk[&c].1.clone())).collect();
        // Every font goes in only if a text uses it, numbered /F1 on as
        // they come: a standard one by name, or the host's file of it (the
        // system's Helvetica and Times), or a font given as a file.
        struct Program {
            /// The PDF name it goes by.
            name: String,
            /// Its file; none for a standard font a reader has of its own.
            file: Option<std::sync::Arc<[u8]>>,
            weight: f32,
            /// A CJK font: a CID font, drawn by glyph number.
            cid: bool,
            /// Where its baseline is, of its size (for its descriptor).
            baseline: f32,
            /// The glyphs it draws, and the characters they are.
            glyphs: std::collections::BTreeMap<u16, char>,
        }
        let mut programs: Vec<Program> = Vec::new();
        let mut program = |name: String, file: Option<&std::sync::Arc<[u8]>>, weight: f32, cid: bool, baseline: f32| {
            match programs.iter().position(|p| p.name == name) {
                Some(k) => k,
                None => {
                    programs.push(Program { name, file: file.cloned(), weight, cid, baseline, glyphs: Default::default() });
                    programs.len() - 1
                }
            }
        };
        let standard_faces = self.standard_faces.clone();
        let mut drawn: Vec<(usize, char)> = Vec::new();
        // The pictures drawn, each once however often it is.
        let mut pictures: Vec<ImageRef> = Vec::new();
        let rgb = |hex: u32| {
            let c = |s: u32| ((hex >> s) & 0xff) as f32 / 255.0;
            format!("{:.3} {:.3} {:.3}", c(16), c(8), c(0))
        };
        // Board units down the page; PDF's y goes up.
        let at = |p: Vector2| format!("{:.2} {:.2}", p.x, h - p.y);
        let path = |lines: &[Vec<Vector2>], origin: Vector2, close: bool| -> String {
            let mut d = String::new();
            for line in lines.iter().filter(|l| !l.is_empty()) {
                for (i, p) in line.iter().enumerate() {
                    d += &format!("{} {}\n", at(origin + *p), if i == 0 { "m" } else { "l" });
                }
                if close {
                    d += "h\n";
                }
            }
            d
        };
        let mut page = format!("{} rg 0 0 {w} {h} re f\n1 J 1 j\n", rgb(PAPER));
        for el in &live {
            let origin = el.origin() - corner;
            if el.kind == Kind::Text {
                if el.container.is_some_and(|c| live.iter().any(|p| p.id == c && p.kind.is_path())) {
                    let [px, py, pw, ph] = label_patch(el, origin, 1.0);
                    // (PDF's y goes up: the patch's bottom-left)
                    page += &format!("{} rg {px:.2} {:.2} {pw:.2} {ph:.2} re f\n", rgb(PAPER), h - (py + ph));
                }
                // Its own font where it was given as a file (the italic file
                // where the family has one, else slanted; bold at its weight
                // where it has a weight axis, else stroked as well), else
                // Helvetica, Times or Courier and their bold and oblique.
                let baseline = baseline_for(&mut self.pens, el.family);
                let weight = if el.bold { 700.0 } else { 400.0 };
                let own = self.embedded_fonts(std::slice::from_ref(el)).into_iter().next().map(|(_, files)| {
                    let (file, file_weight, slant, stroke) = pick_file(&files, el);
                    let css = el.family.css();
                    let mut name: String = css.split(',').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                    if name.is_empty() {
                        name = "Embedded".into();
                    }
                    if el.bold && !stroke {
                        name += "-Bold";
                    }
                    if el.italic && !slant {
                        name += "-Italic";
                    }
                    let _ = weight;
                    let k = program(name, Some(&file), file_weight, false, baseline);
                    (k, slant, stroke)
                });
                // (a standard font's number, 1 to 12, while one stands in)
                let standard = own.is_none().then(|| el.family.pdf_font() as usize + el.bold as usize + 2 * el.italic as usize);
                let (k, slant, stroke) = match (own, standard) {
                    (Some(own), _) => own,
                    (None, Some(n)) => {
                        let file = standard_faces.get(&n);
                        (program(STANDARD_FONTS[n - 1].to_string(), file, 400.0, false, baseline), false, false)
                    }
                    (None, None) => unreachable!(),
                };
                let face = k + 1;
                let lines = text_lines(pen(&mut self.pens, el.family), el);
                page += &format!("BT /F{face} {} Tf {} rg {:.2} w {} RG\n", el.font_size, rgb(el.stroke), el.font_size * 0.035, rgb(el.stroke));
                let measure = pen(&mut self.pens, el.family);
                text_font(measure, el, el.font_size);
                let space = measure.measure_line("x x").0 - measure.measure_line("xx").0;
                for &(i, line, dx, _) in &lines {
                    let y = origin.y + (i as f32 * LINE + baseline) * el.font_size;
                    let lean = if slant { 0.21 } else { 0.0 };
                    // Its turn and its slant, as the text matrix has them (a
                    // PDF's y goes up: the board's clockwise is its
                    // anticlockwise).
                    let (sin, cos) = (-el.angle).sin_cos();
                    let matrix = format!(
                        "{:.4} {:.4} {:.4} {:.4}",
                        cos,
                        sin,
                        lean * cos - sin,
                        lean * sin + cos
                    );
                    // A point of its own frame, on the page.
                    let turned = |x: f32, y: f32| at(el.to_world(Vector2::new(x, y) + corner) - corner);
                    // In runs: what its own font can encode, and the CJK
                    // characters, in the first CJK font that has them (as on
                    // screen), each placed where the screen puts it.
                    let mut runs: Vec<(Option<usize>, String)> = Vec::new();
                    for c in line.chars() {
                        let to = if c.is_ascii() || winansi(c).is_some() {
                            None
                        } else {
                            cjk_files.iter().position(|(_, f)| ttf_glyph(f, c).is_some())
                        };
                        match runs.last_mut() {
                            Some((t, text)) if *t == to => text.push(c),
                            _ => runs.push((to, c.to_string())),
                        }
                    }
                    let mut before = String::new();
                    for (to, text) in runs {
                        let kept = before.trim_end_matches(' ');
                        let skip = if kept.is_empty() { 0.0 } else { measure.measure_line(kept).0 }
                            + (before.len() - kept.len()) as f32 * space;
                        let place = turned(origin.x + dx + skip, y);
                        match to {
                            None => {
                                drawn.extend(text.chars().map(|c| (k, c)));
                                // A standard font (Helvetica for sans, say)
                                // is not the face the board measured: scaled
                                // across to the width it has on screen.
                                let squeeze = if let Some(n) = standard {
                                    let mut width = |s: &str| {
                                        let kept = s.trim_end_matches(' ');
                                        (if kept.is_empty() { 0.0 } else { measure.measure_line(kept).0 })
                                            + (s.len() - kept.len()) as f32 * space
                                    };
                                    let on_screen = width(&format!("{before}{text}")) - width(&before);
                                    let theirs = standard_width(n, &text) / 1000.0 * el.font_size;
                                    if theirs > 0.0 { 100.0 * on_screen / theirs } else { 100.0 }
                                } else {
                                    100.0
                                };
                                page += &format!(
                                    "{} Tr {squeeze:.2} Tz /F{face} {} Tf {matrix} {place} Tm ({}) Tj 100 Tz\n",
                                    if stroke { 2 } else { 0 },
                                    el.font_size,
                                    pdf_string(&text)
                                )
                            }
                            Some(j) => {
                                let (cjk, file) = &cjk_files[j];
                                let name: String =
                                    cjk.family().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()
                                        + if el.bold { "-Bold" } else { "" };
                                let j = program(name, Some(file), weight, true, 0.88);
                                drawn.extend(text.chars().map(|c| (j, c)));
                                let glyphs: String =
                                    text.chars().map(|c| format!("{:04X}", ttf_glyph(file, c).unwrap_or(0))).collect();
                                page += &format!(
                                    "0 Tr /F{} {} Tf {matrix} {place} Tm <{glyphs}> Tj\n",
                                    j + 1,
                                    el.font_size
                                );
                            }
                        }
                        before.push_str(&text);
                    }
                }
                plain_font(measure);
                page += "0 Tr ET\n";
                if el.underline {
                    page += &format!("{} RG {:.2} w\n", rgb(el.stroke), el.font_size * 0.06);
                    for &(i, _, dx, w) in &lines {
                        let y = origin.y + (i as f32 * LINE + baseline + 0.09) * el.font_size;
                        let ends = [Vector2::new(origin.x + dx, y), Vector2::new(origin.x + dx + w, y)]
                            .map(|p| at(el.to_world(p + corner) - corner));
                        page += &format!("{} m {} l S\n", ends[0], ends[1]);
                    }
                }
                continue;
            }
            if let Some(image) = el.image.as_ref().filter(|_| el.kind == Kind::Image) {
                // Drawn by a matrix taking the image's unit square onto its
                // box, turned as it is (its first row at the top).
                let k = match pictures.iter().position(|p| p.id == image.id) {
                    Some(k) => k,
                    None => {
                        pictures.push(image.clone());
                        pictures.len() - 1
                    }
                };
                let place = |x: f32, y: f32| {
                    let v = el.to_world(Vector2::new(x, y)) - corner;
                    (v.x, h - v.y)
                };
                let (bl, br, tl) = (place(el.x, el.y + el.h), place(el.x + el.w, el.y + el.h), place(el.x, el.y));
                page += &format!(
                    "q {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} cm /Im{} Do Q\n",
                    br.0 - bl.0,
                    br.1 - bl.1,
                    tl.0 - bl.0,
                    tl.1 - bl.1,
                    bl.0,
                    bl.1,
                    k + 1
                );
                continue;
            }
            let shape = shape_for(&mut self.shapes, el);
            if let Some(bg) = el.background {
                if !shape.fills.is_empty() {
                    page += &format!("{} rg\n{}f\n", rgb(bg), path(&shape.fills, origin, true));
                }
                if !shape.hatch.is_empty() {
                    page += &format!("{} RG {} w\n{}S\n", rgb(bg), shape.hatch_weight, path(&shape.hatch, origin, false));
                }
            }
            if !shape.ink.is_empty() {
                page += &format!("{} rg\n{}f\n", rgb(el.stroke), path(&shape.ink, origin, true));
            }
            if !shape.strokes.is_empty() {
                page += &format!("{} RG {} w\n{}S\n", rgb(el.stroke), outline_weight(el), path(&shape.strokes, origin, false));
            }
            if !shape.brush.is_empty() {
                page += &format!("{} RG\n", rgb(el.stroke));
                for w in shape.brush.windows(2) {
                    page += &format!("{} w {} m {} l S\n", w[0].1 + w[1].1, at(origin + w[0].0), at(origin + w[1].0));
                }
            }
        }
        let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        for line in save_text(&live).lines() {
            out.extend_from_slice(format!("%{PNG_KEY} {line}\n").as_bytes());
        }
        // The glyphs each program draws.
        for (k, c) in drawn {
            if let Some(g) = programs[k].file.as_ref().and_then(|f| ttf_glyph(f, c)) {
                programs[k].glyphs.insert(g, c);
            }
        }
        // The fonts follow the page's four objects: one for a standard font
        // a reader has, three for a file (the font, its descriptor, the
        // file), five for a CID font (and its CID font and its text map).
        let mut starts = Vec::with_capacity(programs.len());
        let mut next = 5;
        for p in &programs {
            starts.push(next);
            next += match (&p.file, p.cid) {
                (None, _) => 1,
                (Some(_), false) => 3,
                (Some(_), true) => 5,
            };
        }
        let fonts: Vec<String> = starts.iter().enumerate().map(|(k, at)| format!("/F{} {at} 0 R", k + 1)).collect();
        // The pictures after the fonts: a colour JPEG as it is (DCT), any
        // other its pixels deflated, with its alpha as a soft mask where it
        // has any.
        let mut images: Vec<Vec<u8>> = Vec::new();
        let mut xobjects: Vec<String> = Vec::new();
        for (k, image) in pictures.iter().enumerate() {
            let Some(picture) = self.picture(image) else { continue };
            let (pw, ph, rgba) = &*picture;
            let at = next + images.len();
            xobjects.push(format!("/Im{} {at} 0 R", k + 1));
            let stream = |dict: String, data: &[u8]| {
                let mut o = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
                o.extend_from_slice(data);
                o.extend_from_slice(b"\nendstream");
                o
            };
            let opaque = rgba.chunks(4).all(|p| p[3] == 255);
            let mask = if opaque { String::new() } else { format!(" /SMask {} 0 R", at + 1) };
            if image.is_jpeg() && jpeg_components(&image.bytes) == Some(3) && opaque {
                images.push(stream(
                    format!("/Type /XObject /Subtype /Image /Width {pw} /Height {ph} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"),
                    &image.bytes,
                ));
            } else {
                let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                images.push(stream(
                    format!("/Type /XObject /Subtype /Image /Width {pw} /Height {ph} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode{mask}"),
                    &threers::utils::png::zlib(&rgb),
                ));
                if !opaque {
                    let alpha: Vec<u8> = rgba.chunks(4).map(|p| p[3]).collect();
                    images.push(stream(
                        format!("/Type /XObject /Subtype /Image /Width {pw} /Height {ph} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode"),
                        &threers::utils::png::zlib(&alpha),
                    ));
                }
            }
        }
        let xobjects = if xobjects.is_empty() { String::new() } else { format!(" /XObject << {} >>", xobjects.join(" ")) };
        let mut objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents 4 0 R \
                 /Resources << /Font << {} >>{xobjects} >> >>",
                fonts.join(" ")
            ),
            format!("<< /Length {} >>\nstream\n{page}endstream", page.len()),
        ]
        .into_iter()
        .map(String::into_bytes)
        .collect::<Vec<Vec<u8>>>();
        for (p, &at) in programs.iter().zip(&starts) {
            debug_assert_eq!(objects.len() + 1, at);
            let Some(source) = &p.file else {
                objects.push(
                    format!("<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>", p.name).into_bytes(),
                );
                continue;
            };
            // Set at its weight, cut to its glyphs.
            let bytes = export_font(source, p.weight, p.glyphs.values().copied());
            let name = &p.name;
            let file = |at: usize| {
                let mut file = format!("<< /Length {0} /Length1 {0} >>\nstream\n", bytes.len()).into_bytes();
                file.extend_from_slice(&bytes);
                file.extend_from_slice(b"\nendstream");
                let _ = at;
                file
            };
            if !p.cid {
                // Its advances for the characters a PDF string here holds
                // (WinAnsi: ASCII, Latin-1 from 160, Windows-1252's own from
                // 128), in thousandths, from the instance itself.
                let widths: Vec<String> = (32u32..=255)
                    .map(|code| {
                        winansi_char(code)
                            .filter(|_| code != 127)
                            .and_then(|c| ttf_glyph(&bytes, c))
                            .and_then(|g| ttf_advance(&bytes, g))
                            .unwrap_or(0.0)
                    })
                    .map(|w| format!("{w:.0}"))
                    .collect();
                objects.push(
                    format!(
                        "<< /Type /Font /Subtype /TrueType /BaseFont /{name} /FirstChar 32 /LastChar 255 \
                         /Widths [{}] /FontDescriptor {} 0 R /Encoding /WinAnsiEncoding >>",
                        widths.join(" "),
                        at + 1
                    )
                    .into_bytes(),
                );
                objects.push(
                    format!(
                        "<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [-500 -300 1500 1100] \
                         /ItalicAngle 0 /Ascent {:.0} /Descent {:.0} /CapHeight 700 /StemV 80 /FontFile2 {} 0 R >>",
                        p.baseline * 1000.0,
                        (p.baseline - LINE) * 1000.0,
                        at + 2
                    )
                    .into_bytes(),
                );
                objects.push(file(at + 2));
                continue;
            }
            // A CJK font: a Type 0 font over a CID font whose glyphs are
            // drawn by number, its widths for those used, its descriptor, its
            // file, and a map back to the text (to copy and search it).
            let widths: Vec<String> = p
                .glyphs
                .keys()
                .map(|&g| format!("{g} [{:.0}]", ttf_advance(&bytes, g).unwrap_or(1000.0)))
                .collect();
            objects.push(
                format!(
                    "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
                     /DescendantFonts [{} 0 R] /ToUnicode {} 0 R >>",
                    at + 1,
                    at + 4
                )
                .into_bytes(),
            );
            objects.push(
                format!(
                    "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} \
                     /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                     /FontDescriptor {} 0 R /CIDToGIDMap /Identity /DW 1000 /W [{}] >>",
                    at + 2,
                    widths.join(" ")
                )
                .into_bytes(),
            );
            objects.push(
                format!(
                    "<< /Type /FontDescriptor /FontName /{name} /Flags 4 /FontBBox [-200 -300 1200 1100] \
                     /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 /FontFile2 {} 0 R >>",
                    at + 3
                )
                .into_bytes(),
            );
            objects.push(file(at + 3));
            let pairs: Vec<String> = p
                .glyphs
                .iter()
                .map(|(g, c)| {
                    let units: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
                    format!("<{g:04X}> <{units}>")
                })
                .collect();
            let mut map = String::from(
                "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
                 /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
                 /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
                 1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
            );
            for chunk in pairs.chunks(100) {
                map += &format!("{} beginbfchar\n{}\nendbfchar\n", chunk.len(), chunk.join("\n"));
            }
            map += "endcmap\nCMapName currentdict /CMapResource defineresource pop\nend\nend\n";
            objects.push(format!("<< /Length {} >>\nstream\n{map}endstream", map.len()).into_bytes());
        }
        objects.extend(images);
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for o in offsets {
            tail += &format!("{o:010} 00000 n \n");
        }
        tail += &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
        out.extend_from_slice(tail.as_bytes());
        Some(out)
    }

    // -- drawing -----------------------------------------------------------

    fn centre_on_content(&mut self) {
        let live: Vec<&Element> = self.elements.iter().filter(|e| !e.deleted && !e.hidden).collect();
        if live.is_empty() {
            return;
        }
        let mut lo = Vector2::new(f32::MAX, f32::MAX);
        let mut hi = Vector2::new(f32::MIN, f32::MIN);
        for el in live {
            let (a, b) = el.bounds();
            lo = Vector2::new(lo.x.min(a.x), lo.y.min(a.y));
            hi = Vector2::new(hi.x.max(b.x), hi.y.max(b.y));
        }
        // Centred in what the panels leave.
        let u = self.view.sf;
        let (free_lo, free_hi) = if self.compact() {
            let bar = self.ui_layout().panels[0];
            (Vector2::new(0.0, 60.0 * u), Vector2::new(self.size.0 as f32, bar[1]))
        } else {
            (
                Vector2::new(200.0 * u, 70.0 * u),
                Vector2::new(self.size.0 as f32, self.size.1 as f32 - 30.0 * u),
            )
        };
        // Zoomed out until it fits, as a phone needs; never in past 100%.
        let room = free_hi - free_lo - Vector2::new(32.0 * u, 32.0 * u);
        let span = (hi - lo) * self.view.sf;
        self.view.zoom = (room.x / span.x.max(1.0)).min(room.y / span.y.max(1.0)).clamp(0.1, 1.0);
        let mid_screen = (free_lo + free_hi) * 0.5;
        self.view.scroll = (lo + hi) * 0.5 - mid_screen * (1.0 / self.view.scale());
    }

    /// The board and the interface over it.
    fn draw(&mut self, ov: &mut Overlay) {
        self.draw_board(ov);
        self.draw_ui(ov);
    }

    /// The board: its elements, the caret and the selection, without the
    /// interface, for a host that layers the two.
    fn draw_board(&mut self, ov: &mut Overlay) {
        // A finger held on the text takes the caret after a while.
        if self.touch && self.editing.as_ref().is_some_and(|e| e.touch.needs_frame()) {
            let now = self.now as f64;
            self.with_field(|edit, _| edit.touch.tick(&mut edit.field, now));
        }
        let u = self.view.sf;
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        let view = self.view;
        let scale = view.scale();
        let dark = self.dark();
        let pass = self.pass;
        if self.paints_paper && matches!(pass, Pass::All | Pass::Base) {
            ov.no_stroke();
            ov.fill(color(self.palette().paper));
            ov.rect(0.0, 0.0, sw, sh);
        }
        // The grid, under everything: every line where they are far enough
        // apart, every fifth (or twenty-fifth) zoomed out; only across what is
        // drawn again.
        if self.grid && matches!(pass, Pass::All | Pass::Base) {
            let mut step = GRID;
            while step * scale < 10.0 * u {
                step *= 5.0;
            }
            let [x0, y0, x1, y1] = self.clip.unwrap_or([0.0, 0.0, sw, sh]);
            let (lo, hi) = (view.to_board(Vector2::new(x0, y0)), view.to_board(Vector2::new(x1, y1)));
            ov.no_fill();
            ov.stroke_alpha(color(self.palette().border), 0.9);
            ov.stroke_weight(1.0 * u);
            let mut x = (lo.x / step).floor() * step;
            while x <= hi.x {
                let sx = view.to_screen(Vector2::new(x, 0.0)).x;
                ov.line(sx, y0, sx, y1);
                x += step;
            }
            let mut y = (lo.y / step).floor() * step;
            while y <= hi.y {
                let sy = view.to_screen(Vector2::new(0.0, y)).y;
                ov.line(x0, sy, x1, sy);
                y += step;
            }
        }
        let in_pass = |id: u64, layer: &Option<(std::collections::HashSet<u64>, std::collections::HashSet<u64>)>| {
            match (pass, layer) {
                (Pass::All, _) | (_, None) => pass != Pass::Live,
                (Pass::Base, Some((lifted, live))) => !lifted.contains(&id) && !live.contains(&id),
                (Pass::Lifted, Some((lifted, _))) => lifted.contains(&id),
                (Pass::Live, Some((_, live))) => live.contains(&id),
            }
        };

        // The board.
        let paper = color(self.palette().paper);
        let paths: std::collections::HashSet<u64> =
            self.elements.iter().filter(|e| !e.deleted && e.kind.is_path()).map(|e| e.id).collect();
        let faces = self.faces;
        let typed = self.editing.as_ref().map(|e| e.id);
        // The pictures' pixels, decoded before the board is drawn.
        let images: Vec<ImageRef> =
            self.elements.iter().filter(|e| !e.deleted).filter_map(|e| e.image.clone()).collect();
        let pictures: HashMap<u64, std::sync::Arc<(u32, u32, Vec<u8>)>> =
            images.iter().filter_map(|i| self.picture(i).map(|p| (i.id, p))).collect();
        let App {
            elements,
            shapes,
            rasters,
            layer,
            pens,
            text_rasters,
            ..
        } = self;
        let [cx0, cy0, cx1, cy1] = self.clip.unwrap_or([0.0, 0.0, sw, sh]);
        for el in elements.iter().filter(|e| !e.deleted && !e.hidden && in_pass(e.id, layer)) {
            let (lo, hi) = el.bounds();
            let margin = (outline_weight(el) + 8.0) * scale;
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            if b.x < cx0 - margin || b.y < cy0 - margin || a.x > cx1 + margin || a.y > cy1 + margin {
                continue;
            }
            if el.kind == Kind::Image {
                let Some(picture) = el.image.as_ref().and_then(|i| pictures.get(&i.id)) else { continue };
                match picture_raster_for(rasters, el, picture, scale) {
                    Some(r) => {
                        let at = view.to_screen(el.origin() + r.lo);
                        ov.image(at.x.round(), at.y.round(), r.width as f32, r.height as f32, &r.rgba, r.width, r.height, 1.0, Some((cx0, cy0, cx1, cy1)));
                    }
                    None => {
                        let at = view.to_screen(el.origin());
                        let (iw, ih, rgba) = &**picture;
                        ov.image(at.x, at.y, el.w * scale, el.h * scale, rgba, *iw, *ih, 1.0, Some((cx0, cy0, cx1, cy1)));
                    }
                }
                continue;
            }
            if el.kind == Kind::Text {
                let at = view.to_screen(el.origin());
                if el.container.is_some_and(|c| paths.contains(&c)) {
                    let [x, y, w, h] = label_patch(el, at, scale);
                    ov.no_stroke();
                    ov.fill(paper);
                    ov.rounded_rect(x, y, w, h, 4.0 * scale);
                }
                // Drawn once in its family's font, then copied.
                let angle = if typed == Some(el.id) { 0.0 } else { el.angle };
                match text_raster_for(text_rasters, pens, el, scale, dark, faces, angle) {
                    Some(r) => {
                        let at = view.to_screen(el.origin() + r.lo);
                        ov.image(at.x.round(), at.y.round(), r.width as f32, r.height as f32, &r.rgba, r.width, r.height, 1.0, Some((cx0, cy0, cx1, cy1)));
                    }
                    None => paint_text(ov, el, at, scale, dark, BASELINE),
                }
                continue;
            }
            let shape = shape_for(shapes, el);
            match raster_for(rasters, el, shape, scale, dark) {
                Some(r) => {
                    let at = view.to_screen(el.origin() + r.lo);
                    ov.image(
                        at.x.round(),
                        at.y.round(),
                        r.width as f32,
                        r.height as f32,
                        &r.rgba,
                        r.width,
                        r.height,
                        1.0,
                        Some((cx0, cy0, cx1, cy1)),
                    );
                }
                None => paint_shape(ov, el, shape, view.to_screen(el.origin()), scale, dark),
            }
        }
        let live: std::collections::HashSet<u64> =
            self.elements.iter().filter(|e| !e.deleted).map(|e| e.id).collect();
        self.shapes.retain(|id, _| live.contains(id));
        self.rasters.retain(|id, _| live.contains(id));
        self.text_rasters.retain(|id, _| live.contains(id));
        // The selection and the rest go with what is dragged, or with
        // everything; the board under a drag and its live arrows have none.
        if !matches!(pass, Pass::All | Pass::Lifted) {
            return;
        }

        // The text being typed: its selection, or its caret (blinking but
        // while it moves), and a finger's handles.
        if let Some(edit) = &self.editing
            && let Some(el) = self.get(edit.id).cloned()
            && let Some(layout) = self.text_layout(edit.id)
        {
            let edit = self.editing.as_ref().unwrap();
            let (lo, hi) = edit.field.selection();
            let ink = color(themed(el.stroke, dark));
            if lo != hi {
                ov.no_stroke();
                ov.fill_alpha(color(ACCENT), 0.28);
                for r in layout.selection(lo, hi) {
                    ov.rect(r[0], r[1], r[2] - r[0], r[3] - r[1]);
                }
            } else if (self.now * 2.0) as i64 % 2 == 0 || edit.touch.engaged() {
                let c = layout.caret(edit.field.caret);
                ov.no_fill();
                ov.stroke(if edit.touch.engaged() { color(ACCENT) } else { ink });
                ov.stroke_weight(1.5 * u);
                ov.line(c.x, c.y + c.height * 0.1, c.x, c.y + c.height * 0.9);
            }
            if self.touch
                && let Some(h) = edit.touch.handles(&edit.field, &mut |i| layout.caret(i))
            {
                ov.no_fill();
                ov.stroke(color(ACCENT));
                ov.stroke_weight(2.0 * u);
                ov.line(h.start.x, h.start.y, h.start.x, h.start.y + h.start.height);
                ov.line(h.end.x, h.end.y, h.end.x, h.end.y + h.end.height);
                ov.no_stroke();
                ov.fill(color(ACCENT));
                ov.circle(h.start_knob.0, h.start_knob.1, 5.0 * u);
                ov.circle(h.end_knob.0, h.end_knob.1, 5.0 * u);
            }
        }

        // The selection.
        ov.no_fill();
        for &id in &self.selected {
            let Some(el) = self.get(id) else { continue };
            ov.stroke(color(ACCENT));
            ov.stroke_weight(1.0 * u);
            ov.no_fill();
            if el.angle != 0.0 && !el.kind.is_path() {
                // Its own box, turned as it is.
                let pad = 4.0 / view.zoom;
                let (x0, y0, x1, y1) = (el.x - pad, el.y - pad, el.x + el.w + pad, el.y + el.h + pad);
                let corners: Vec<Vector2> = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
                    .iter()
                    .map(|&(x, y)| view.to_screen(el.to_world(Vector2::new(x, y))))
                    .collect();
                ov.polyline(&corners);
                continue;
            }
            let (lo, hi) = el.bounds();
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            let p = 4.0 * u;
            ov.rect(a.x - p, a.y - p, b.x - a.x + 2.0 * p, b.y - a.y + 2.0 * p);
        }
        // Several things: one handle above them all, that turns them together.
        if let Some(((lo, hi), at)) = self.group_handle() {
            let pad = 8.0 * u;
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            ov.no_fill();
            ov.stroke_alpha(color(ACCENT), 0.5);
            ov.stroke_weight(1.0 * u);
            ov.rect(a.x - pad, a.y - pad, b.x - a.x + 2.0 * pad, b.y - a.y + 2.0 * pad);
            let s = view.to_screen(at);
            let r = (if self.touch { 6.0 } else { 4.0 }) * u * 1.6;
            ov.fill(color(self.palette().panel));
            ov.stroke(color(ACCENT));
            ov.circle(s.x, s.y, r);
            let arc: Vec<Vector2> = (0..=10)
                .map(|i| {
                    let a = -2.2 + 3.6 * i as f32 / 10.0;
                    Vector2::new(s.x + a.cos() * r * 0.5, s.y + a.sin() * r * 0.5)
                })
                .collect();
            ov.polyline(&arc);
        }
        if let [id] = self.selected[..]
            && let Some(el) = self.get(id) {
                let r = (if self.touch { 6.0 } else { 4.0 }) * u;
                for (handle, at) in self.handles(el) {
                    let s = view.to_screen(at);
                    ov.fill(color(self.palette().panel));
                    ov.stroke(color(ACCENT));
                    ov.stroke_weight(1.0 * u);
                    match handle {
                        // A bend: round.
                        Handle::Point(_) => ov.circle(s.x, s.y, r * 1.1),
                        // Where a stretch would bend: a faint dot.
                        Handle::Mid(_) => {
                            ov.no_stroke();
                            ov.fill_alpha(color(ACCENT), 0.45);
                            ov.circle(s.x, s.y, r * 0.75);
                        }
                        // Turning: a round one, with a curved arrow in it.
                        Handle::Rotate => {
                            let r = r * 1.6;
                            ov.circle(s.x, s.y, r);
                            let arc: Vec<Vector2> = (0..=10)
                                .map(|i| {
                                    let a = -2.2 + 3.6 * i as f32 / 10.0;
                                    Vector2::new(s.x + a.cos() * r * 0.5, s.y + a.sin() * r * 0.5)
                                })
                                .collect();
                            ov.polyline(&arc);
                            let tip = *arc.last().unwrap();
                            ov.line(tip.x, tip.y, tip.x + r * 0.35, tip.y - r * 0.05);
                        }
                        _ => ov.rounded_rect(s.x - r, s.y - r, 2.0 * r, 2.0 * r, 2.0 * u),
                    }
                }
            }
        if let Drag::Select { start, now, .. } = &self.drag {
            let (a, b) = (view.to_screen(*start), view.to_screen(*now));
            ov.fill_alpha(color(ACCENT), 0.08);
            ov.stroke(color(ACCENT));
            ov.stroke_weight(1.0 * u);
            ov.rect(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs());
        }
        // What an arrow end would attach to if let go here.
        let attaching = match &self.drag {
            Drag::Create { id, .. } => self.get(*id).filter(|e| e.kind == Kind::Arrow).map(|e| e.id),
            Drag::Resize { original, handle, .. }
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) =>
            {
                Some(original.id)
            }
            _ => None,
        };
        if let Some(target) = attaching
            .and_then(|id| self.bind_target(view.to_board(self.pointer), id))
            .and_then(|t| self.get(t))
        {
            let (lo, hi) = target.bounds();
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            let p = 6.0 * u;
            ov.no_fill();
            ov.stroke_alpha(color(ACCENT), 0.35);
            ov.stroke_weight(4.0 * u);
            ov.rounded_rect(a.x - p, a.y - p, b.x - a.x + 2.0 * p, b.y - a.y + 2.0 * p, 6.0 * u);
        }

        // Connectors on the shapes an arrow's end comes near: the one it
        // would snap to, larger.
        if let Some((arrow, _, shapes)) = self.connecting() {
            let snapped = self.connector_at(self.pointer, arrow);
            for id in shapes {
                let Some(el) = self.get(id) else { continue };
                for anchor in connectors(el) {
                    let at = view.to_screen(connector_point(el, anchor));
                    if snapped == Some((id, anchor)) {
                        ov.no_stroke();
                        ov.fill_alpha(color(ACCENT), 0.25);
                        ov.circle(at.x, at.y, 9.0 * u);
                        ov.fill(color(ACCENT));
                        ov.circle(at.x, at.y, 4.5 * u);
                    } else {
                        ov.fill(color(self.palette().panel));
                        ov.stroke(color(ACCENT));
                        ov.stroke_weight(1.5 * u);
                        ov.circle(at.x, at.y, 3.5 * u);
                    }
                }
            }
        }

        // The edit menu, as iOS draws it: a dark bar of choices.
        let menu = self.edit_menu();
        if let (Some((first, _)), Some((last, _))) = (menu.first(), menu.last()) {
            let (x0, y0, x1, y1) = (first[0], first[1], last[2], first[3]);
            ov.fill_alpha(Color::BLACK, 0.25);
            ov.shadow(x0, y0 + 2.0 * u, x1 - x0, y1 - y0, 9.0 * u, 6.0 * u);
            ov.no_stroke();
            ov.fill(color(0x2c2c2e));
            ov.rounded_rect(x0, y0, x1 - x0, y1 - y0, 9.0 * u);
            ov.text_size(14.0 * u);
            for (i, (r, action)) in menu.iter().enumerate() {
                if i > 0 {
                    ov.fill(color(0x48484a));
                    ov.rect(r[0], r[1] + 8.0 * u, 1.0 * u, r[3] - r[1] - 16.0 * u);
                }
                ov.fill(Color::WHITE);
                ov.text_centered((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5 - 9.0 * u, action.label());
            }
        }
    }

    /// What [`draw_board`](Self::draw_board) would draw, for a host that
    /// redraws only what changed: a key that changes whenever everything
    /// must be drawn again (the view, the size, the theme), and each thing
    /// drawn as `(id, key, [x0, y0, x1, y1])` — its state and the overlay
    /// pixels it can reach, selection, handles and highlights included.
    /// Between two frames with the same first key, only the rectangles of
    /// entries that came, went or changed need drawing again.
    // A page's; a window draws everything every frame.
    #[allow(dead_code)]
    fn board_frame(&mut self) -> (u64, Vec<(u64, u64, [f32; 4])>) {
        let u = self.view.sf;
        let view = self.view;
        let scale = view.scale();
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        let mut whole = DefaultHasher::new();
        (view.scroll.x.to_bits(), view.scroll.y.to_bits(), view.zoom.to_bits(), u.to_bits()).hash(&mut whole);
        (self.size, self.dark(), self.paints_paper, self.touch, self.faces, self.grid).hash(&mut whole);

        let attaching = match &self.drag {
            Drag::Create { id, .. } => self.get(*id).filter(|e| e.kind == Kind::Arrow).map(|e| e.id),
            Drag::Resize { original, handle, .. }
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) =>
            {
                Some(original.id)
            }
            _ => None,
        };
        let target = attaching.and_then(|id| self.bind_target(view.to_board(self.pointer), id));
        let single = self.selected.len() == 1;
        let mut out = Vec::new();
        for el in self.elements.iter().filter(|e| !e.deleted) {
            let (lo, hi) = el.bounds();
            // Its strokes' wobble, the selection's box and handles, and the
            // ring round an arrow's target all fall inside this.
            // (and the handle that turns it, standing above)
            let margin = (outline_weight(el) + 8.0) * scale + 40.0 * u;
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            let rect = [a.x - margin, a.y - margin, b.x + margin, b.y + margin];
            if rect[2] < 0.0 || rect[3] < 0.0 || rect[0] > sw || rect[1] > sh {
                continue;
            }
            let mut h = DefaultHasher::new();
            let selected = self.selected.contains(&el.id);
            (el.version, selected, selected && single, target == Some(el.id)).hash(&mut h);
            if let Some(edit) = self.editing.as_ref().filter(|e| e.id == el.id) {
                let f = &edit.field;
                (f.anchor, f.caret, (self.now * 2.0) as i64 % 2 == 0, edit.touch.engaged()).hash(&mut h);
            }
            out.push((el.id, h.finish(), rect));
        }
        if let Drag::Select { start, now, .. } = &self.drag {
            let (a, b) = (view.to_screen(*start), view.to_screen(*now));
            let mut h = DefaultHasher::new();
            for v in [a.x, a.y, b.x, b.y] {
                v.to_bits().hash(&mut h);
            }
            let m = 2.0 * u;
            out.push((u64::MAX, h.finish(), [a.x.min(b.x) - m, a.y.min(b.y) - m, a.x.max(b.x) + m, a.y.max(b.y) + m]));
        }
        // The box and handle round several things selected.
        if let Some(((lo, hi), at)) = self.group_handle() {
            let mut h = DefaultHasher::new();
            for v in [lo.x, lo.y, hi.x, hi.y] {
                v.to_bits().hash(&mut h);
            }
            let (a, b, t) = (view.to_screen(lo), view.to_screen(hi), view.to_screen(at));
            let m = 20.0 * u;
            out.push((u64::MAX - 3, h.finish(), [a.x - m, t.y - m, b.x + m, b.y + m]));
        }
        // Connectors showing round the shapes an arrow's end is near.
        if let Some((arrow, _, shapes)) = self.connecting() {
            let snapped = self.connector_at(self.pointer, arrow);
            let mut h = DefaultHasher::new();
            (&shapes, snapped.map(|(id, a)| (id, a.map(f32::to_bits)))).hash(&mut h);
            let rect = shapes.iter().filter_map(|&id| self.get(id)).map(|e| {
                let (lo, hi) = e.bounds();
                let (a, b) = (view.to_screen(lo), view.to_screen(hi));
                let m = 12.0 * u;
                [a.x - m, a.y - m, b.x + m, b.y + m]
            }).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
            if let Some(rect) = rect {
                for (id, v) in shapes.iter().enumerate() {
                    (id, v).hash(&mut h);
                }
                out.push((u64::MAX - 2, h.finish(), rect));
            }
        }
        // The edit menu reaches past the text; its handles' knobs too.
        let menu = self.edit_menu();
        if let Some(r) = menu.iter().map(|m| m.0).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) {
            let mut h = DefaultHasher::new();
            for (r, a) in &menu {
                (r.map(f32::to_bits), format!("{a:?}")).hash(&mut h);
            }
            let m = 12.0 * u;
            out.push((u64::MAX - 1, h.finish(), [r[0] - m, r[1] - m, r[2] + m, r[3] + m]));
        }
        (whole.finish(), out)
    }

    /// Everything [`draw_ui`](Self::draw_ui) draws from: the same key, the
    /// same pixels, so a host can leave an unchanged interface alone.
    // A page's; a window draws both every frame.
    #[allow(dead_code)]
    fn ui_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let s = self.current();
        let hover = if self.touch {
            None
        } else {
            self.ui_layout().items.iter().position(|i| inside(i.rect, self.pointer))
        };
        let status = self.status.as_ref().filter(|(_, at)| self.now - at < 3.0).map(|(m, _)| m.as_str());
        let count = self.elements.iter().filter(|e| !e.deleted).count();
        (self.size, self.view.sf.to_bits(), self.tool, self.selected.is_empty(), self.menu_open, self.style_open)
            .hash(&mut h);
        (self.theme, self.dark(), self.can_open, self.touch, hover, status, count).hash(&mut h);
        (s.stroke, s.background, s.fill, s.width.to_bits(), s.roughness.to_bits(), s.heads, s.elbow, self.heads_apply()).hash(&mut h);
        (s.font_size.to_bits(), s.bold, s.italic, s.underline, s.align, s.family, self.text_apply(), self.faces).hash(&mut h);
        self.han.hash(&mut h);
        (self.undo.is_empty(), self.redo.is_empty(), (self.view.zoom * 100.0).round() as i32).hash(&mut h);
        (self.grid, self.snap_angles, self.several, self.layers_open, self.layers_from).hash(&mut h);
        if let Drag::Layer { id, to, .. } = self.drag {
            (id, to).hash(&mut h);
        }
        if self.layers_open {
            for id in self.layer_ids() {
                let flags = self.get(id).map(|e| (e.kind.name(), e.hidden, e.locked));
                (id, self.layer_name(id), self.selected.contains(&id), flags).hash(&mut h);
            }
        } else {
            self.selected.len().hash(&mut h);
        }
        h.finish()
    }

    fn draw_ui(&mut self, ov: &mut Overlay) {
        let u = self.view.sf;
        let layout = self.ui_layout();
        let pal = self.palette();
        let dark = self.dark();
        for r in &layout.panels {
            ov.fill_alpha(Color::BLACK, pal.shadow);
            ov.shadow(r[0], r[1] + 1.0 * u, r[2], r[3], 10.0 * u, 6.0 * u);
            ov.fill(color(pal.panel));
            ov.stroke(color(pal.border));
            ov.stroke_weight(1.0 * u);
            ov.rounded_rect(r[0], r[1], r[2], r[3], 10.0 * u);
        }
        ov.no_stroke();
        ov.fill(color(pal.label));
        ov.text_size(12.0 * u);
        for &(x, y, label) in &layout.labels {
            ov.text(x, y, label);
        }
        for (n, item) in layout.items.iter().enumerate() {
            let [x, y, w, h] = item.rect;
            let (cx, cy) = (x + w * 0.5, y + h * 0.5);
            let active = self.active(item.action);
            let hover = !self.touch && inside(item.rect, self.pointer);
            let ink = color(pal.ink);
            let lit = color(if active { pal.active } else { pal.hover });
            match item.action {
                UiAction::Command(Command::Theme(t)) => {
                    ov.no_stroke();
                    if active || hover {
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    ov.fill(ink);
                    ov.text_size(13.0 * u);
                    ov.text_centered(cx, cy - 8.5 * u, t.label());
                }
                UiAction::Command(Command::Han(c)) => {
                    ov.no_stroke();
                    if active || hover {
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    ov.fill(ink);
                    ov.text_size(13.0 * u);
                    ov.text_centered(cx, cy - 8.5 * u, c.label());
                }
                UiAction::Layer(id) => {
                    ov.no_stroke();
                    if active || hover {
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    let k = 7.0 * u;
                    let icon_x = x + 8.0 * u + k;
                    ov.no_fill();
                    ov.stroke(ink);
                    ov.stroke_weight(1.4 * u);
                    let tool = match self.get(id).map(|e| e.kind) {
                        Some(Kind::Rectangle) => Some(Tool::Rectangle),
                        Some(Kind::Diamond) => Some(Tool::Diamond),
                        Some(Kind::Ellipse) => Some(Tool::Ellipse),
                        Some(Kind::Arrow) => Some(Tool::Arrow),
                        Some(Kind::Line) => Some(Tool::Line),
                        Some(Kind::Freedraw) => Some(Tool::Freedraw),
                        Some(Kind::Text) => Some(Tool::Text),
                        _ => None,
                    };
                    match tool {
                        Some(t) => tool_icon(ov, t, icon_x, cy, k, u, ink),
                        None => {
                            // A picture: a frame with a hill in it.
                            ov.rounded_rect(icon_x - k, cy - 0.75 * k, 2.0 * k, 1.5 * k, 1.5 * u);
                            ov.polyline(&[
                                Vector2::new(icon_x - k, cy + 0.6 * k),
                                Vector2::new(icon_x - 0.2 * k, cy - 0.1 * k),
                                Vector2::new(icon_x + 0.3 * k, cy + 0.3 * k),
                                Vector2::new(icon_x + k, cy - 0.3 * k),
                            ]);
                        }
                    }
                    ov.no_stroke();
                    let hidden = self.get(id).is_some_and(|e| e.hidden);
                    ov.fill(if hidden { color(pal.disabled) } else { ink });
                    ov.text_size(13.0 * u);
                    ov.text(icon_x + k + 10.0 * u, cy - 8.0 * u, &self.layer_name(id));
                }
                UiAction::LayerHide(_) | UiAction::LayerLock(_) => {
                    // Faint as they are by default; in ink once on.
                    if hover {
                        ov.no_stroke();
                        ov.fill(lit);
                        ov.rounded_rect(x + 2.0 * u, y + 2.0 * u, w - 4.0 * u, h - 4.0 * u, 6.0 * u);
                    }
                    let k = 6.5 * u;
                    ov.no_fill();
                    ov.stroke(if active { ink } else { color(pal.disabled) });
                    ov.stroke_weight(1.4 * u);
                    let v = |a: f32, b: f32| Vector2::new(cx + a * k, cy + b * k);
                    if let UiAction::LayerHide(_) = item.action {
                        // An eye; struck through when hidden.
                        let lid = |s: f32| -> Vec<Vector2> {
                            (0..=12).map(|i| {
                                let t = i as f32 / 12.0 * 2.0 - 1.0;
                                v(t, s * 0.6 * (1.0 - t * t))
                            }).collect()
                        };
                        ov.polyline(&lid(1.0));
                        ov.polyline(&lid(-1.0));
                        ov.circle(cx, cy, 0.28 * k);
                        if active {
                            ov.line(cx - k, cy + k, cx + k, cy - k);
                        }
                    } else {
                        // A padlock; its shackle open when unlocked.
                        ov.rounded_rect(cx - 0.7 * k, cy - 0.1 * k, 1.4 * k, 1.1 * k, 1.5 * u);
                        // (unlocked: lifted, its left leg out of the body)
                        let lift = if active { 0.0 } else { -0.3 };
                        let mut shackle = Vec::new();
                        if active {
                            shackle.push(v(-0.42, -0.1));
                        }
                        for i in 0..=10 {
                            let a = std::f32::consts::PI * (1.0 + i as f32 / 10.0);
                            shackle.push(v(0.42 * a.cos(), -0.55 + lift + 0.42 * a.sin()));
                        }
                        shackle.push(v(0.42, -0.1));
                        ov.polyline(&shackle);
                    }
                }
                UiAction::LayersPage(on) => {
                    if hover {
                        ov.no_stroke();
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    ov.no_fill();
                    ov.stroke(ink);
                    ov.stroke_weight(1.6 * u);
                    let d = if on { 4.0 * u } else { -4.0 * u };
                    ov.polyline(&[Vector2::new(cx - 7.0 * u, cy - d), Vector2::new(cx, cy + d), Vector2::new(cx + 7.0 * u, cy - d)]);
                }
                UiAction::Command(c @ (Command::Grid | Command::Angles)) => {
                    ov.no_stroke();
                    if active || hover {
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    ov.fill(ink);
                    ov.text_size(13.0 * u);
                    ov.text_centered(cx, cy - 8.5 * u, if c == Command::Grid { "Grid" } else { "Angles" });
                }
                UiAction::Command(c) if c.row().is_some() && w > 2.0 * h => {
                    if hover {
                        ov.no_stroke();
                        ov.fill(color(pal.hover));
                        ov.rounded_rect(x, y, w, h, 6.0 * u);
                    }
                    ov.no_stroke();
                    ov.fill(ink);
                    ov.text_size(14.0 * u);
                    ov.text(x + 10.0 * u, cy - 9.0 * u, c.row().unwrap());
                }
                UiAction::Command(c) => {
                    if active || hover {
                        ov.no_stroke();
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 8.0 * u);
                    }
                    let ink = if self.enabled(item.action) { ink } else { color(pal.disabled) };
                    command_icon(ov, c, cx, cy, 9.0 * u, u, ink, color(pal.panel));
                }
                UiAction::Tool(tool) => {
                    if active || hover {
                        ov.no_stroke();
                        ov.fill(lit);
                        ov.rounded_rect(x, y, w, h, 8.0 * u);
                    }
                    tool_icon(ov, tool, cx, cy, 9.0 * u, u, ink);
                    if !self.compact() {
                        // The number key that picks it; a phone has none.
                        ov.no_stroke();
                        ov.fill(color(pal.number));
                        ov.text_size(9.0 * u);
                        ov.text_right(x + w - 3.0 * u, y + h - 13.0 * u, &(n + 1).to_string());
                    }
                }
                _ => {
                    ov.fill(color(pal.panel));
                    ov.stroke(color(if active { ACCENT } else { pal.swatch_border }));
                    ov.stroke_weight(if active { 2.0 } else { 1.0 } * u);
                    ov.rounded_rect(x, y, w, h, 6.0 * u);
                    let k = 7.0 * u;
                    match item.action {
                        UiAction::Stroke(c) => {
                            ov.no_stroke();
                            ov.fill(color(themed(c, dark)));
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 3.0 * u);
                        }
                        UiAction::Background(None) => {
                            ov.no_fill();
                            ov.stroke(color(0xe03131));
                            ov.stroke_weight(1.5 * u);
                            ov.line(cx - k, cy + k, cx + k, cy - k);
                        }
                        UiAction::Background(Some(c)) => {
                            ov.no_stroke();
                            ov.fill(color(themed(c, dark)));
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 3.0 * u);
                        }
                        UiAction::Fill(Fill::Solid) => {
                            ov.no_stroke();
                            ov.fill(ink);
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 2.0 * u);
                        }
                        UiAction::Fill(f) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.0 * u);
                            let square = [
                                Vector2::new(cx - k, cy - k),
                                Vector2::new(cx + k, cy - k),
                                Vector2::new(cx + k, cy + k),
                                Vector2::new(cx - k, cy + k),
                            ];
                            let mut lines = Vec::new();
                            fill_pattern(&mut Rng::new(1), &square, f, 3.5 * u, 0.0, &mut lines);
                            ov.stroke_weight((if f == Fill::Dots { 2.2 } else { 1.0 }) * u);
                            for line in &lines {
                                ov.polyline(line);
                            }
                        }
                        UiAction::Width(wt) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(wt * 1.2 * u);
                            ov.line(cx - k, cy, cx + k, cy);
                        }
                        UiAction::Rough(r) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.5 * u);
                            if r == 0.0 {
                                ov.line(cx - k, cy, cx + k, cy);
                            } else {
                                ov.wavy_line(cx - k, cy, cx + k, r * 1.2 * u, 7.0 * u / r);
                            }
                        }
                        UiAction::Arrange(how) => {
                            // A line where they line up and two bars against
                            // it; spread, three bars evenly apart.
                            ov.no_stroke();
                            ov.fill(ink);
                            let t = 1.4 * u;
                            let bar = |ov: &mut Overlay, across: bool, at: f32, from: f32, len: f32| {
                                if across {
                                    ov.rect(from, at - 1.6 * u, len, 3.2 * u);
                                } else {
                                    ov.rect(at - 1.6 * u, from, 3.2 * u, len);
                                }
                            };
                            match how {
                                Arrange::Left | Arrange::Center | Arrange::Right => {
                                    let x = match how {
                                        Arrange::Left => cx - k,
                                        Arrange::Right => cx + k,
                                        _ => cx,
                                    };
                                    ov.rect(x - t * 0.5, cy - k, t, 2.0 * k);
                                    for (dy, len) in [(-0.45 * k, 1.5 * k), (0.45 * k, 1.0 * k)] {
                                        let from = match how {
                                            Arrange::Left => x + t,
                                            Arrange::Right => x - t - len,
                                            _ => x - len * 0.5,
                                        };
                                        bar(ov, true, cy + dy, from, len);
                                    }
                                }
                                Arrange::Top | Arrange::Middle | Arrange::Bottom => {
                                    let y = match how {
                                        Arrange::Top => cy - k,
                                        Arrange::Bottom => cy + k,
                                        _ => cy,
                                    };
                                    ov.rect(cx - k, y - t * 0.5, 2.0 * k, t);
                                    for (dx, len) in [(-0.45 * k, 1.5 * k), (0.45 * k, 1.0 * k)] {
                                        let from = match how {
                                            Arrange::Top => y + t,
                                            Arrange::Bottom => y - t - len,
                                            _ => y - len * 0.5,
                                        };
                                        bar(ov, false, cx + dx, from, len);
                                    }
                                }
                                Arrange::SpreadX => {
                                    for (i, len) in [1.2, 1.8, 1.0].into_iter().enumerate() {
                                        bar(ov, false, cx + (i as f32 - 1.0) * 0.85 * k, cy - len * k * 0.5, len * k);
                                    }
                                }
                                Arrange::SpreadY => {
                                    for (i, len) in [1.2, 1.8, 1.0].into_iter().enumerate() {
                                        bar(ov, true, cy + (i as f32 - 1.0) * 0.85 * k, cx - len * k * 0.5, len * k);
                                    }
                                }
                            }
                        }
                        UiAction::AddFont => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.6 * u);
                            ov.line(cx - 0.6 * k, cy, cx + 0.6 * k, cy);
                            ov.line(cx, cy - 0.6 * k, cx, cy + 0.6 * k);
                        }
                        UiAction::Family(f) => {
                            // "Aa" in the family itself, drawn by its pen.
                            let size = (w.min(h)).ceil() as u32;
                            let canvas = pen(&mut self.pens, f);
                            canvas.resize(size, size);
                            canvas.clear();
                            canvas.no_stroke();
                            canvas.fill(ink);
                            let px = 14.0 * u;
                            canvas.text_size(px);
                            canvas.text_centered(size as f32 * 0.5, size as f32 * 0.5 - px * 0.62, "Aa");
                            let rgba = canvas.pixels().to_vec();
                            ov.image(x.round(), y.round(), size as f32, size as f32, &rgba, size, size, 1.0, None);
                            // Which one, while they all look like sans.
                            if let Some(tag) = f.tag().filter(|_| !self.has_face(f)) {
                                ov.no_stroke();
                                ov.fill(color(pal.number));
                                ov.text_size(8.5 * u);
                                ov.text_right(x + w - 2.5 * u, y + h - 11.0 * u, tag);
                            }
                        }
                        UiAction::FontSize(f) => {
                            ov.no_stroke();
                            ov.fill(ink);
                            let px = (f * 0.55) * u;
                            ov.text_size(px);
                            ov.text_centered(cx, cy - px * 0.62, "A");
                        }
                        UiAction::Text(flag) => {
                            ov.no_stroke();
                            ov.fill(ink);
                            let px = 14.0 * u;
                            ov.text_size(px);
                            let (letter, bold, italic) = match flag {
                                TextFlag::Bold => ("B", true, false),
                                TextFlag::Italic => ("I", false, true),
                                TextFlag::Underline => ("U", false, false),
                            };
                            ov.text_weight(if bold { 700 } else { 400 });
                            ov.text_italic(italic);
                            ov.text_centered(cx, cy - px * 0.62, letter);
                            plain_font(ov);
                            if flag == TextFlag::Underline {
                                ov.no_fill();
                                ov.stroke(ink);
                                ov.stroke_weight(1.2 * u);
                                ov.line(cx - 0.45 * k, cy + 0.85 * k, cx + 0.45 * k, cy + 0.85 * k);
                            }
                        }
                        UiAction::Align(a) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.4 * u);
                            for (i, w) in [1.0, 0.6, 0.85].into_iter().enumerate() {
                                let y = cy + (i as f32 - 1.0) * 0.6 * k;
                                let x0 = cx - k + (2.0 * k - 2.0 * k * w) * a.share();
                                ov.line(x0, y, x0 + 2.0 * k * w, y);
                            }
                        }
                        UiAction::Elbow(elbow) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.5 * u);
                            let v = |x: f32, y: f32| Vector2::new(cx + x * k, cy + y * k);
                            if elbow {
                                ov.polyline(&[v(-1.0, 0.7), v(0.0, 0.7), v(0.0, -0.7), v(1.0, -0.7)]);
                            } else {
                                ov.polyline(&catmull_rom(&[v(-1.0, 0.7), v(-0.1, 0.5), v(0.2, -0.6), v(1.0, -0.7)], 8));
                            }
                        }
                        UiAction::Heads(h) => {
                            ov.no_fill();
                            ov.stroke(ink);
                            ov.stroke_weight(1.5 * u);
                            let (a, b) = (Vector2::new(cx - k, cy), Vector2::new(cx + k, cy));
                            ov.line(a.x, a.y, b.x, b.y);
                            let head = |ov: &mut Overlay, at: Vector2, dir: f32| match h {
                                Heads::Arrow | Heads::Both => ov.polyline(&[
                                    at + Vector2::new(-0.55 * k * dir, -0.45 * k),
                                    at,
                                    at + Vector2::new(-0.55 * k * dir, 0.45 * k),
                                ]),
                                Heads::Triangle => {
                                    ov.fill(ink);
                                    ov.polygon(&[
                                        at,
                                        at + Vector2::new(-0.7 * k * dir, -0.4 * k),
                                        at + Vector2::new(-0.7 * k * dir, 0.4 * k),
                                    ]);
                                    ov.no_fill();
                                }
                                Heads::Dot => {
                                    ov.fill(ink);
                                    ov.circle(at.x, at.y, 0.28 * k);
                                    ov.no_fill();
                                }
                                Heads::Bar => ov.line(at.x, at.y - 0.45 * k, at.x, at.y + 0.45 * k),
                                Heads::None => {}
                            };
                            head(ov, b, 1.0);
                            if h == Heads::Both {
                                head(ov, a, -1.0);
                            }
                        }
                        UiAction::Tool(_)
                        | UiAction::Command(_)
                        | UiAction::Layer(_)
                        | UiAction::LayerHide(_)
                        | UiAction::LayerLock(_)
                        | UiAction::LayersPage(_) => {}
                    }
                }
            }
        }
        // Where a layer dragged would go: a line between rows; the row
        // dragged, dimmed.
        if let Drag::Layer { id, to: Some(to), .. } = self.drag {
            let rows: Vec<(u64, [f32; 4])> = layout
                .items
                .iter()
                .filter_map(|i| if let UiAction::Layer(l) = i.action { Some((l, i.rect)) } else { None })
                .collect();
            let from = self.layers_from.min(self.layer_ids().len().saturating_sub(1));
            if let Some(&(_, r)) = rows.iter().find(|(l, _)| *l == id) {
                ov.no_stroke();
                ov.fill_alpha(Color::BLACK, 0.06);
                ov.rounded_rect(r[0], r[1], r[2], r[3], 6.0 * u);
            }
            let k = to.saturating_sub(from);
            let line = match rows.get(k) {
                Some(&(_, r)) => Some((r[0], r[1], r[2])),
                None => rows.last().map(|&(_, r)| (r[0], r[1] + r[3], r[2])),
            };
            if let Some((x, y, w)) = line {
                ov.fill(color(ACCENT));
                ov.rounded_rect(x + 4.0 * u, y - 1.5 * u, w - 8.0 * u, 3.0 * u, 1.5 * u);
            }
        }

        // The read-outs along the bottom; in the compact layout only a
        // message, above the panels at the bottom.
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        if self.compact() {
            let above = layout.panels.iter().skip(1).filter(|r| r[1] > sh * 0.5).fold(layout.panels[0][1], |y, r| y.min(r[1]));
            if let Some((message, at)) = &self.status
                && self.now - at < 3.0 {
                    ov.no_stroke();
                    ov.text_size(13.0 * u);
                    ov.fill(color(pal.message));
                    ov.text_centered(sw * 0.5, above - 24.0 * u, message);
                }
            return;
        }
        ov.no_stroke();
        ov.text_size(12.0 * u);
        ov.fill(color(pal.hint));
        ov.text(
            14.0 * u,
            sh - 24.0 * u,
            "double-click: label  ·  wheel: pan  ·  pinch, Cmd +/-: zoom  ·  Cmd Z: undo  ·  Cmd S: save  ·  Cmd E: export PNG",
        );
        let count = self.elements.iter().filter(|e| !e.deleted).count();
        ov.text_right(
            sw - 14.0 * u,
            sh - 24.0 * u,
            &format!("{count} elements  ·  {:.0}%", self.view.zoom * 100.0),
        );
        if let Some((message, at)) = &self.status
            && self.now - at < 3.0 {
                ov.fill(color(pal.message));
                ov.text(14.0 * u, sh - 44.0 * u, message);
            }
    }

    fn cursor(&self) -> Pointer {
        let p = self.view.to_board(self.pointer);
        if self.ui_layout().items.iter().any(|i| inside(i.rect, self.pointer)) {
            return Pointer::Hand;
        }
        match self.tool {
            Tool::Text => Pointer::Text,
            Tool::Select if self.handle_at(self.pointer).is_some() || self.element_at(p).is_some() => {
                Pointer::Hand
            }
            _ => Pointer::Default,
        }
    }

    // -- the demo board ----------------------------------------------------

    fn demo(&mut self) {
        let boxed =|app: &mut App, kind, x, y, w, h, bg, fill, label: &str| {
            app.style.background = bg;
            app.style.fill = fill;
            let mut el = app.new_element(kind, Vector2::new(x, y));
            el.w = w;
            el.h = h;
            let id = app.add(el);
            let mut text = app.new_element(Kind::Text, Vector2::new(x, y));
            text.container = Some(id);
            text.background = None;
            text.text = label.into();
            app.add(text);
            id
        };
        let idea = boxed(self, Kind::Rectangle, 0.0, 120.0, 190.0, 90.0, Some(0xa5d8ff), Fill::Hachure, "An idea");
        let good = boxed(self, Kind::Diamond, 290.0, 95.0, 200.0, 140.0, Some(0xffec99), Fill::CrossHatch, "Good?");
        let ship = boxed(self, Kind::Ellipse, 600.0, 20.0, 190.0, 100.0, Some(0xb2f2bb), Fill::Solid, "Ship it");
        let rework = boxed(self, Kind::Rectangle, 600.0, 230.0, 190.0, 90.0, Some(0xffc9c9), Fill::Hachure, "Rework");
        let arrow = |app: &mut App, from: u64, to: u64| {
            let (a, b) = (app.get(from).unwrap().center(), app.get(to).unwrap().center());
            let mut el = app.new_element(Kind::Arrow, a);
            el.background = None;
            el.points = vec![Vector2::new(0.0, 0.0), b - a];
            el.start_bind = Some(from);
            el.end_bind = Some(to);
            app.add(el);
        };
        arrow(self, idea, good);
        arrow(self, good, ship);
        arrow(self, good, rework);

        self.style.background = None;
        let mut title = self.new_element(Kind::Text, Vector2::new(0.0, -10.0));
        title.text = "Shipping, roughly".into();
        title.font_size = 34.0;
        self.add(title);
        let mut underline = self.new_element(Kind::Freedraw, Vector2::new(0.0, 36.0));
        underline.stroke = 0xe03131;
        underline.points = (0..=60)
            .map(|i| {
                let t = i as f32 / 60.0;
                Vector2::new(t * 280.0, (t * 9.0).sin() * 3.0 + t * 4.0)
            })
            .collect();
        self.add(underline);
        let mut note = self.new_element(Kind::Text, Vector2::new(300.0, 360.0));
        note.text = "drag a shape: its arrows follow\ndouble-click one to change its label".into();
        note.font_size = 16.0;
        note.stroke = 0x868e96;
        self.add(note);
        self.style = App::new("", 0).style;
        let elements = std::mem::take(&mut self.elements);
        self.set_elements(elements);
    }
}

fn shape_for<'a>(cache: &'a mut HashMap<u64, (u64, Shape)>, el: &Element) -> &'a Shape {
    let key = el.shape_key();
    let entry = cache.entry(el.id).or_insert_with(|| (key, build_shape(el)));
    if entry.0 != key {
        *entry = (key, build_shape(el));
    }
    &entry.1
}

/// The element painted on its own canvas at `scale`, repainted only when its
/// shape or the zoom changed; `None` when that canvas would be too big.
/// A family's pen: an overlay with its font set once, that its texts are
/// measured with and drawn by, and where its font's baseline is (once
/// measured).
struct Pen {
    overlay: Overlay,
    baseline: Option<f32>,
}

impl Pen {
    fn new(overlay: Overlay) -> Pen {
        Pen { overlay, baseline: None }
    }
}

/// The pen `family`'s text is measured and drawn with: its own, or sans
/// while it has none.
fn pen_of(pens: &mut HashMap<Family, Pen>, family: Family) -> &mut Pen {
    let family = if pens.contains_key(&family) { family } else { Family::Sans };
    pens.entry(family).or_insert_with(|| Pen::new(Overlay::new(1, 1)))
}

/// The overlay `family`'s text is measured and drawn with.
fn pen(pens: &mut HashMap<Family, Pen>, family: Family) -> &mut Overlay {
    &mut pen_of(pens, family).overlay
}

/// Where `family`'s font (sans while it has none) puts its baseline below
/// the top of a line, as a share of its size: the foot of an "H" it draws.
/// Fonts differ a good deal (Noteworthy's sits well below DejaVu's), and an
/// underline, an SVG's or a PDF's text go by it.
fn baseline_for(pens: &mut HashMap<Family, Pen>, family: Family) -> f32 {
    let pen = pen_of(pens, family);
    if let Some(b) = pen.baseline {
        return b;
    }
    let canvas = &mut pen.overlay;
    let size = 100u32;
    canvas.resize(size, size * 2);
    canvas.clear();
    plain_font(canvas);
    canvas.no_stroke();
    canvas.fill(Color::BLACK);
    canvas.text_size(size as f32);
    canvas.text(4.0, 0.0, "H");
    let foot = (0..size * 2)
        .rev()
        .find(|&y| (0..size).any(|x| canvas.pixels()[((y * size + x) * 4 + 3) as usize] > 128))
        .map_or(BASELINE, |y| (y + 1) as f32 / size as f32);
    pen.baseline = Some(foot);
    foot
}

/// An RGBA picture (straight alpha) turned by `angle` about its middle, on
/// a canvas grown to hold it: the turned picture and its size. Sampled
/// bilinearly, premultiplied, so edges stay clean.
fn turn_rgba(src: &[u8], w: u32, h: u32, angle: f32) -> (Vec<u8>, u32, u32) {
    let (s, c) = angle.sin_cos();
    let (fw, fh) = (w as f32, h as f32);
    let w2 = (fw * c.abs() + fh * s.abs()).ceil() as u32 + 2;
    let h2 = (fw * s.abs() + fh * c.abs()).ceil() as u32 + 2;
    let texel = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return [0.0; 4];
        }
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        let a = src[i + 3] as f32;
        [src[i] as f32 * a, src[i + 1] as f32 * a, src[i + 2] as f32 * a, a]
    };
    let mut out = vec![0u8; (w2 * h2 * 4) as usize];
    for y in 0..h2 {
        for x in 0..w2 {
            // Back into the picture: turned the other way about the middles.
            let (dx, dy) = (x as f32 + 0.5 - w2 as f32 * 0.5, y as f32 + 0.5 - h2 as f32 * 0.5);
            let sx = dx * c + dy * s + fw * 0.5 - 0.5;
            let sy = -dx * s + dy * c + fh * 0.5 - 0.5;
            let (x0, y0) = (sx.floor() as i32, sy.floor() as i32);
            let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
            let mut p = [0.0f32; 4];
            for (ox, oy, wgt) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                let t = texel(x0 + ox, y0 + oy);
                for k in 0..4 {
                    p[k] += t[k] * wgt;
                }
            }
            if p[3] <= 0.0 {
                continue;
            }
            let i = ((y * w2 + x) * 4) as usize;
            out[i] = (p[0] / p[3]).round().clamp(0.0, 255.0) as u8;
            out[i + 1] = (p[1] / p[3]).round().clamp(0.0, 255.0) as u8;
            out[i + 2] = (p[2] / p[3]).round().clamp(0.0, 255.0) as u8;
            out[i + 3] = p[3].round().clamp(0.0, 255.0) as u8;
        }
    }
    (out, w2, h2)
}

/// A picture drawn once at `scale` into its box (turned as it is), and kept
/// until its file, box, turn or the scale change; `None` when it would be
/// too large to keep.
fn picture_raster_for<'a>(
    cache: &'a mut HashMap<u64, Raster>,
    el: &Element,
    picture: &(u32, u32, Vec<u8>),
    scale: f32,
) -> Option<&'a Raster> {
    let mut h = DefaultHasher::new();
    (el.image.as_ref().map(|i| i.id), el.w.to_bits(), el.h.to_bits(), el.angle.to_bits()).hash(&mut h);
    let key = h.finish();
    let (width, height) = ((el.w * scale).ceil().max(1.0) as u32, (el.h * scale).ceil().max(1.0) as u32);
    if width > MAX_RASTER || height > MAX_RASTER {
        cache.remove(&el.id);
        return None;
    }
    if !cache.get(&el.id).is_some_and(|r| r.key == key && r.scale == scale) {
        let (iw, ih, rgba) = picture;
        let mut canvas = Overlay::new(width, height);
        canvas.image(0.0, 0.0, width as f32, height as f32, rgba, *iw, *ih, 1.0, None);
        let (rgba, width, height, lo) = if el.angle == 0.0 {
            (canvas.pixels().to_vec(), width, height, Vector2::new(0.0, 0.0))
        } else {
            let (rgba, w2, h2) = turn_rgba(canvas.pixels(), width, height, el.angle);
            let pivot = Vector2::new(el.w * 0.5, el.h * 0.5);
            (rgba, w2, h2, pivot - Vector2::new(w2 as f32, h2 as f32) * (0.5 / scale))
        };
        cache.insert(el.id, Raster { key, scale, dark: false, lo, width, height, rgba });
    }
    cache.get(&el.id)
}

/// A text drawn once at `scale` in its family's font, and kept until it, its
/// look or the fonts change; `None` when it would be too large to keep.
#[allow(clippy::too_many_arguments)]
fn text_raster_for<'a>(
    cache: &'a mut HashMap<u64, Raster>,
    pens: &mut HashMap<Family, Pen>,
    el: &Element,
    scale: f32,
    dark: bool,
    faces: u64,
    // (its turn as drawn: none while it is typed into)
    angle: f32,
) -> Option<&'a Raster> {
    let mut h = DefaultHasher::new();
    (&el.text, el.family, el.font_size.to_bits(), el.bold, el.italic, el.underline, el.align, angle.to_bits()).hash(&mut h);
    (el.stroke, el.w.to_bits(), el.h.to_bits(), faces).hash(&mut h);
    let key = h.finish();
    // Room for an italic's lean and a hand's flourishes past the box.
    let pad = (el.font_size * 0.35 * scale).ceil() + 2.0;
    let width = (el.w * scale + 2.0 * pad).ceil() as u32;
    let height = (el.h * scale + 2.0 * pad).ceil() as u32;
    if width > MAX_RASTER || height > MAX_RASTER {
        cache.remove(&el.id);
        return None;
    }
    let fresh = cache.get(&el.id).is_some_and(|r| r.key == key && r.scale == scale && r.dark == dark);
    if !fresh {
        let baseline = baseline_for(pens, el.family);
        let canvas = pen(pens, el.family);
        canvas.resize(width, height);
        canvas.clear();
        paint_text(canvas, el, Vector2::new(pad, pad), scale, dark, baseline);
        let lo = Vector2::new(-pad / scale, -pad / scale);
        let (rgba, width, height, lo) = if angle == 0.0 {
            (canvas.pixels().to_vec(), width, height, lo)
        } else {
            // Turned about the middle of its box, and placed so it is.
            let (rgba, w2, h2) = turn_rgba(canvas.pixels(), width, height, angle);
            let middle = lo + Vector2::new(width as f32, height as f32) * (0.5 / scale);
            let pivot = Vector2::new(el.w * 0.5, el.h * 0.5);
            let turned = pivot + turn(middle - pivot, angle);
            (rgba, w2, h2, turned - Vector2::new(w2 as f32, h2 as f32) * (0.5 / scale))
        };
        cache.insert(el.id, Raster { key, scale, dark, lo, width, height, rgba });
    }
    cache.get(&el.id)
}

fn raster_for<'a>(
    cache: &'a mut HashMap<u64, Raster>,
    el: &Element,
    shape: &Shape,
    scale: f32,
    dark: bool,
) -> Option<&'a Raster> {
    let key = el.shape_key();
    let pad = outline_weight(el) + 3.0;
    let lo = shape.lo - Vector2::new(pad, pad);
    let span = (shape.hi - shape.lo) + Vector2::new(2.0 * pad, 2.0 * pad);
    let (width, height) = ((span.x * scale).ceil() as u32 + 1, (span.y * scale).ceil() as u32 + 1);
    if width > MAX_RASTER || height > MAX_RASTER {
        cache.remove(&el.id);
        return None;
    }
    let fresh = cache.get(&el.id).is_some_and(|r| r.key == key && r.scale == scale && r.dark == dark);
    if !fresh {
        let mut canvas = Overlay::new(width, height);
        paint_shape(&mut canvas, el, shape, lo * -scale, scale, dark);
        cache.insert(
            el.id,
            Raster {
                key,
                scale,
                dark,
                lo,
                width,
                height,
                rgba: canvas.pixels().to_vec(),
            },
        );
    }
    cache.get(&el.id)
}

/// `el` as `original` turned by `by` about `center`: a shape or a text swings
/// its middle round it and turns as much itself; a line turns its points.
fn turn_about(el: &mut Element, original: &Element, center: Vector2, by: f32) {
    let wrap = |a: f32| (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    if original.kind.is_path() {
        let o = original.origin();
        let turned: Vec<Vector2> = original.points.iter().map(|&q| center + turn(o + q - center, by)).collect();
        el.x = turned[0].x;
        el.y = turned[0].y;
        el.points = turned.iter().map(|&q| q - turned[0]).collect();
    } else {
        let middle = center + turn(original.pivot() - center, by);
        el.x = middle.x - original.w * 0.5;
        el.y = middle.y - original.h * 0.5;
        let angle = wrap(original.angle + by);
        el.angle = if angle.abs() < 1e-6 { 0.0 } else { angle };
    }
    el.version += 1;
}

/// Move the dragged handle to `target`.
/// (`snap`: turns to the angle step always, not only near one)
fn resize(el: &mut Element, original: &Element, handle: Handle, target: Vector2, pad: f32, snap: bool) {
    match handle {
        Handle::Start | Handle::End => {
            if handle == Handle::Start {
                el.start_bind = None;
            } else {
                el.end_bind = None;
            }
            // Keep the other end, and the bends, where they are.
            let (s, e) = (original.start(), original.end());
            let (s, e) = if handle == Handle::Start { (target, e) } else { (s, target) };
            let o = original.origin();
            let n = original.points.len();
            // (an elbow's corners are routed again from its ends)
            let bends = if original.elbow { 1..1 } else { 1..n - 1 };
            el.x = s.x;
            el.y = s.y;
            el.points = std::iter::once(Vector2::new(0.0, 0.0))
                .chain(original.points[bends].iter().map(|&q| o + q - s))
                .chain(std::iter::once(e - s))
                .collect();
        }
        Handle::Point(i) => {
            // From the arrow as the drag found it (layout has moved its ends since).
            (el.x, el.y) = (original.x, original.y);
            el.points = original.points.clone();
            el.points[i] = target - original.origin();
        }
        Handle::Mid(i) => {
            // A bend only once it moves: a click on the handle adds nothing.
            let halves = catmull_rom(&original.points, 2);
            let middle = original.origin() + halves[2 * i + 1];
            (el.x, el.y) = (original.x, original.y);
            el.points = original.points.clone();
            if target.distance_to(middle) > 1e-3 {
                el.points.insert(i + 1, target - original.origin());
            }
        }
        Handle::Rotate => {
            // Its turn: the way the handle is from its middle, a quarter turn
            // on (the handle starts above), drawn to the nearest 15° near one.
            let c = if original.kind.is_path() { original.center() } else { original.pivot() };
            let d = target - c;
            let mut angle = snap_angle(d.y.atan2(d.x) + std::f32::consts::FRAC_PI_2, snap);
            angle = (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            if original.kind.is_path() {
                // A line's turn is its points'.
                let o = original.origin();
                let turned: Vec<Vector2> = original.points.iter().map(|&q| c + turn(o + q - c, angle)).collect();
                el.x = turned[0].x;
                el.y = turned[0].y;
                el.points = turned.iter().map(|&q| q - turned[0]).collect();
            } else {
                el.angle = if angle.abs() < 1e-6 { 0.0 } else { angle };
            }
        }
        Handle::Corner(_) if original.angle != 0.0 && !original.kind.is_path() => {
            // In its own frame: the opposite corner stays where it is on the
            // board, the box grows from it, and is turned back into place.
            let mut flat = original.clone();
            flat.angle = 0.0;
            let mut grown = flat.clone();
            resize(&mut grown, &flat, handle, original.to_local(target), pad, snap);
            let middle = original.to_world(grown.pivot());
            el.w = grown.w;
            el.h = grown.h;
            el.x = middle.x - el.w * 0.5;
            el.y = middle.y - el.h * 0.5;
        }
        Handle::Corner(c) => {
            let (lo, hi) = original.bounds();
            // The handles sit `pad` outside the box.
            let (lo, hi) = (lo - Vector2::new(pad, pad), hi + Vector2::new(pad, pad));
            let corners = [lo, Vector2::new(hi.x, lo.y), hi, Vector2::new(lo.x, hi.y)];
            let fixed = corners[(c + 2) % 4];
            let a = Vector2::new(fixed.x.min(target.x) + pad, fixed.y.min(target.y) + pad);
            let b = Vector2::new(fixed.x.max(target.x) - pad, fixed.y.max(target.y) - pad);
            let b = Vector2::new(b.x.max(a.x + 1.0), b.y.max(a.y + 1.0));
            if el.kind == Kind::Freedraw {
                let (olo, ohi) = original.bounds();
                let (os, ns) = (ohi - olo, b - a);
                let sx = if os.x > 1e-3 { ns.x / os.x } else { 1.0 };
                let sy = if os.y > 1e-3 { ns.y / os.y } else { 1.0 };
                el.x = a.x;
                el.y = a.y;
                el.points = original
                    .points
                    .iter()
                    .map(|&p| {
                        let w = original.origin() + p - olo;
                        Vector2::new(w.x * sx, w.y * sy)
                    })
                    .collect();
            } else if el.kind == Kind::Image {
                // A picture keeps its proportions: grown by the more of the
                // two, from the corner that stays.
                let k = ((b.x - a.x) / original.w.max(1e-3)).max((b.y - a.y) / original.h.max(1e-3));
                let (w, h) = (original.w * k, original.h * k);
                el.x = if target.x >= fixed.x { a.x } else { b.x - w };
                el.y = if target.y >= fixed.y { a.y } else { b.y - h };
                el.w = w;
                el.h = h;
            } else {
                el.x = a.x;
                el.y = a.y;
                el.w = b.x - a.x;
                el.h = b.y - a.y;
            }
        }
    }
    el.version += 1;
}

fn tool_icon(ov: &mut Overlay, tool: Tool, cx: f32, cy: f32, k: f32, u: f32, ink: Color) {
    ov.no_fill();
    ov.stroke(ink);
    ov.stroke_weight(1.6 * u);
    let v = |x: f32, y: f32| Vector2::new(cx + x * k, cy + y * k);
    match tool {
        Tool::Select => {
            ov.fill(ink);
            ov.no_stroke();
            ov.polygon(&[v(-0.5, -0.9), v(0.6, 0.15), v(0.05, 0.2), v(0.35, 0.85), v(0.1, 0.95), v(-0.2, 0.3), v(-0.5, 0.65)]);
        }
        Tool::Rectangle => ov.rounded_rect(cx - k, cy - 0.75 * k, 2.0 * k, 1.5 * k, 2.0 * u),
        Tool::Diamond => ov.polygon(&[v(0.0, -1.0), v(1.0, 0.0), v(0.0, 1.0), v(-1.0, 0.0)]),
        Tool::Ellipse => ov.circle(cx, cy, k),
        Tool::Arrow => {
            ov.line(cx - k, cy + k, cx + k, cy - k);
            ov.polyline(&[v(0.1, -1.0), v(1.0, -1.0), v(1.0, -0.1)]);
        }
        Tool::Line => ov.line(cx - k, cy + 0.6 * k, cx + k, cy - 0.6 * k),
        Tool::Freedraw => ov.wavy_line(cx - k, cy, cx + k, 0.35 * k, 0.9 * k),
        Tool::Text => {
            ov.no_stroke();
            ov.fill(ink);
            ov.text_size(17.0 * u);
            ov.text_centered(cx, cy - 11.0 * u, "A");
        }
        Tool::Hand => {
            ov.line(cx - k, cy, cx + k, cy);
            ov.line(cx, cy - k, cx, cy + k);
            for (a, b, c) in [
                (v(-0.7, -0.3), v(-1.0, 0.0), v(-0.7, 0.3)),
                (v(0.7, -0.3), v(1.0, 0.0), v(0.7, 0.3)),
                (v(-0.3, -0.7), v(0.0, -1.0), v(0.3, -0.7)),
                (v(-0.3, 0.7), v(0.0, 1.0), v(0.3, 0.7)),
            ] {
                ov.polyline(&[a, b, c]);
            }
        }
    }
}

/// A command button's picture, `k` its half-size.
#[allow(clippy::too_many_arguments)]
fn command_icon(ov: &mut Overlay, command: Command, cx: f32, cy: f32, k: f32, u: f32, ink: Color, panel: Color) {
    ov.no_fill();
    ov.stroke(ink);
    ov.stroke_weight(1.6 * u);
    let v = |x: f32, y: f32| Vector2::new(cx + x * k, cy + y * k);
    match command {
        Command::Menu => {
            for y in [-0.6, 0.0, 0.6] {
                ov.line(cx - 0.85 * k, cy + y * k, cx + 0.85 * k, cy + y * k);
            }
        }
        Command::Undo | Command::Redo => {
            // A hook: along the top, round the right, back along the bottom,
            // with the head at the start. Redo is its mirror.
            let s = if command == Command::Undo { 1.0 } else { -1.0 };
            let mut hook = vec![v(-0.8 * s, -0.45)];
            for i in 0..=12 {
                let th = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.0;
                hook.push(v((0.25 + 0.55 * th.cos()) * s, 0.1 + 0.55 * th.sin()));
            }
            hook.push(v(-0.4 * s, 0.65));
            ov.polyline(&hook);
            ov.polyline(&[v(-0.45 * s, -0.8), v(-0.8 * s, -0.45), v(-0.45 * s, -0.1)]);
        }
        Command::Duplicate => {
            ov.rounded_rect(cx - 0.9 * k, cy - 0.9 * k, 1.2 * k, 1.2 * k, 2.0 * u);
            ov.fill(panel);
            ov.rounded_rect(cx - 0.3 * k, cy - 0.3 * k, 1.2 * k, 1.2 * k, 2.0 * u);
        }
        Command::Delete => {
            ov.line(cx - 0.9 * k, cy - 0.6 * k, cx + 0.9 * k, cy - 0.6 * k);
            ov.polyline(&[v(-0.3, -0.6), v(-0.3, -0.9), v(0.3, -0.9), v(0.3, -0.6)]);
            ov.polyline(&[v(-0.65, -0.6), v(-0.5, 0.9), v(0.5, 0.9), v(0.65, -0.6)]);
            ov.line(cx - 0.15 * k, cy - 0.25 * k, cx - 0.15 * k, cy + 0.55 * k);
            ov.line(cx + 0.15 * k, cy - 0.25 * k, cx + 0.15 * k, cy + 0.55 * k);
        }
        Command::Group | Command::Ungroup => {
            // Two squares, and a frame round them: dashed corners, or (to
            // ungroup) only its corners, broken open.
            ov.rounded_rect(cx - 0.55 * k, cy - 0.55 * k, 0.6 * k, 0.6 * k, 1.5 * u);
            ov.rounded_rect(cx - 0.05 * k, cy - 0.05 * k, 0.6 * k, 0.6 * k, 1.5 * u);
            let reach = if command == Command::Group { 0.35 } else { 0.2 };
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = v(0.95 * sx, 0.95 * sy);
                ov.polyline(&[v(0.95 * sx, 0.95 * sy - reach * sy), corner, v(0.95 * sx - reach * sx, 0.95 * sy)]);
            }
            if command == Command::Group {
                ov.line(cx - 0.25 * k, cy - 0.95 * k, cx + 0.25 * k, cy - 0.95 * k);
                ov.line(cx - 0.25 * k, cy + 0.95 * k, cx + 0.25 * k, cy + 0.95 * k);
                ov.line(cx - 0.95 * k, cy - 0.25 * k, cx - 0.95 * k, cy + 0.25 * k);
                ov.line(cx + 0.95 * k, cy - 0.25 * k, cx + 0.95 * k, cy + 0.25 * k);
            }
        }
        Command::Layers => {
            // Three sheets stacked.
            for dy in [0.55, 0.0, -0.55] {
                ov.polyline(&[v(-0.9, dy), v(0.0, dy - 0.4), v(0.9, dy), v(0.0, dy + 0.4), v(-0.9, dy)]);
            }
        }
        Command::Several => {
            // Two ticked boxes.
            for (dx, dy) in [(-0.35, -0.35), (0.35, 0.35)] {
                ov.rounded_rect(cx + (dx - 0.5) * k, cy + (dy - 0.5) * k, k, k, 1.5 * u);
                ov.polyline(&[v(dx - 0.28, dy), v(dx - 0.05, dy + 0.22), v(dx + 0.3, dy - 0.25)]);
            }
        }
        Command::SelectAll => {
            // A dashed frame round three dots.
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                ov.polyline(&[v(0.95 * sx, 0.95 * sy - 0.35 * sy), v(0.95 * sx, 0.95 * sy), v(0.95 * sx - 0.35 * sx, 0.95 * sy)]);
            }
            ov.no_stroke();
            ov.fill(ink);
            for x in [-0.45, 0.0, 0.45] {
                ov.circle(cx + x * k, cy, 0.13 * k);
            }
        }
        Command::Front | Command::Back => {
            // What is selected (filled) over the other square, or under it;
            // an arrow up or down.
            let up = command == Command::Front;
            let other = |ov: &mut Overlay| {
                ov.fill(panel);
                ov.rounded_rect(cx - 0.95 * k, cy - 0.75 * k, 0.95 * k, 0.95 * k, 1.5 * u);
            };
            if up {
                other(ov);
            }
            ov.fill(ink);
            ov.rounded_rect(cx - 0.55 * k, cy - 0.2 * k, 0.95 * k, 0.95 * k, 1.5 * u);
            if !up {
                other(ov);
            }
            ov.no_fill();
            let b = if up { -0.85 } else { 0.85 };
            ov.line(cx + 0.8 * k, cy - b * k, cx + 0.8 * k, cy + b * k);
            ov.polyline(&[v(0.55, b - 0.3 * f32::signum(b)), v(0.8, b), v(1.05, b - 0.3 * f32::signum(b))]);
        }
        Command::Style => {
            ov.circle(cx, cy, 0.9 * k);
            ov.no_stroke();
            for (i, c) in [0xe03131, 0x2f9e44, 0x1971c2].into_iter().enumerate() {
                let th = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 3.0;
                ov.fill(color(c));
                ov.circle(cx + 0.42 * k * th.cos(), cy + 0.42 * k * th.sin(), 0.28 * k);
            }
        }
        Command::Open
        | Command::Save
        | Command::ExportPng
        | Command::ExportSvg
        | Command::ExportPdf
        | Command::UploadFont
        | Command::InsertImage
        | Command::Copy
        | Command::Cut
        | Command::Paste
        | Command::Han(_)
        | Command::Grid
        | Command::Angles
        | Command::Theme(_) => {}
    }
}
