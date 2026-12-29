//! Charts with axes: bars (side by side for several series, or across),
//! stacked bars, lines, stacked areas and scatter plots, and donuts, on
//! d3's scales — a linear one rounded out to
//! round numbers for the values ([`ScaleLinear::nice`]), bands for bars
//! ([`ScaleBand`]), evenly spaced points for lines — with gridlines at its
//! ticks, labelled to the places the step needs (and 1.5K past a thousand),
//! a legend for two or more series, and values labelled where they fit.
//! [`Chart::interact`] adds a readout on hover and focus, a crosshair on
//! lines, and arrow keys from one category to the next.

use std::cell::Cell;
use std::rc::Rc;

use threers_math::{tick_decimals, ScaleBand, ScaleLinear};

use super::{summary, text_box};

mod more;
use crate::environment::{css_color, Token};
use crate::input::{Event, Input, Phase};
use crate::states::Appearance;
use crate::style::Rgba;
use crate::tree::{NodeId, Ui};
use crate::{style, Display, Length, Role, Semantics};

/// What a [`chart`] draws its series as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    /// Bars from zero; several series side by side in each category.
    #[default]
    Bars,
    /// Each category's series on one bar, the positive up from zero and
    /// the negative down (d3's `stackOffsetDiverging`).
    StackedBars,
    /// A line through each series' values.
    Lines,
    /// Each series a band on the ones before it (d3's `stack` and `area`):
    /// how a whole splits, as it changes.
    StackedArea,
    /// Bars across, from zero on the left: for long names, and rankings.
    /// Several series side by side in each row.
    HorizontalBars,
    /// A dot per value at its series' [`x`](Series::x) and its value: how
    /// two measures go together. A point is named by its category. With
    /// [`sizes`](Series::sizes), a bubble chart: each dot's area its size
    /// (d3's `scaleSqrt`).
    Scatter,
    /// A cell per category and series, coloured by its value: one hue light
    /// to dark, or two from a grey middle when the values cross zero. The
    /// categories across, the series down; a key of the colours under it.
    Heatmap,
    /// The first series' values counted into bins between round numbers
    /// (d3's `bin`, Sturges' count of them): how they are spread.
    Histogram,
    /// The first series' values as changes, each bar from the running total
    /// to the next, gains and losses in two colours, the total last: how a
    /// start becomes an end.
    Waterfall,
    /// A stem and a dot for each value: bars with less ink, for many
    /// categories or values close together.
    Lollipop,
    /// The first two series as a dot each per category, a line between:
    /// the gap between two values (before and after, this group and that),
    /// a row per category.
    Dumbbell,
    /// The first series' values as tiles whose areas they are, as near
    /// square as they go (d3's `treemapSquarify`), shaded by value: many
    /// parts of a whole.
    Treemap,
    /// Stacked areas around a middle that moves as little as it can (d3's
    /// `stackOffsetWiggle`), smooth: how parts rise and fall, more than
    /// their sizes. Set [`ChartStyle::offset`] for another.
    Streamgraph,
    /// The first series' values as stages, each a bar centred under the one
    /// before, narrower as fewer go on; each stage's share of the one
    /// before beside it.
    Funnel,
    /// Each category's first series value as a bar against its second
    /// series value as a target mark, on a track: how near, and which side.
    Bullet,
    /// Each category an axis out from a middle, each series a shape through
    /// its values (d3's `lineRadial`): several measures of a few things.
    Radar,
    /// Each series' [`spans`](Series::spans) as bars from their start to
    /// their end across, a row per category: a schedule, a Gantt chart.
    RangeBars,
    /// The first series' values as shares of a hundred squares, ten by ten,
    /// a colour per category: a share anyone can count.
    Waffle,
    /// The first series' values a day each, a column per week and a row per
    /// weekday (from [`ChartStyle::first_weekday`]), shaded by value: a year
    /// of activity at a glance. Categories name the days in the readout.
    Calendar,
    /// Each category a wedge of the same angle, its area its value (d3's
    /// `scaleRadial`), the series stacked outward: Nightingale's rose, for
    /// a cycle of months or hours.
    Rose,
    /// The first two categories as two columns, each series a line from its
    /// value in one to its value in the other, labelled at both ends: who
    /// rose and who fell.
    Slope,
    /// A small line chart per series on one scale, side by side: many
    /// series compared without a tangle. A readout on one shows the same
    /// category on all.
    SmallMultiples,
    /// Each category's [`samples`](Series::samples) as a box from quartile
    /// to quartile around the median, whiskers to the furthest within 1.5
    /// boxes of it, the rest as dots: how spread out, and where.
    BoxPlot,
    /// The first series' values as parts of a ring (d3's `pie` and `arc`),
    /// each category a slice, clockwise from the top in their order; past
    /// eight, the smallest are one slice, "Other". The total in the middle,
    /// a key beside it.
    Donut,
    /// Each category's [`samples`](Series::samples) as a violin: how thick
    /// they lie at each value (a Gaussian kernel density, Silverman's
    /// bandwidth), mirrored, on one scale for all; the middle half and the
    /// median inside. A box plot's shape, and the bumps it hides.
    Violin,
    /// Each category's [`samples`](Series::samples) as a dot each at its
    /// value, nudged aside as little as keeps them apart: every value, and
    /// where they pile up.
    Beeswarm,
    /// Each category's [`samples`](Series::samples) of the first series as
    /// a density curve along one axis, a row each, overlapping the row
    /// over it (a joyplot): many spreads compared.
    Ridgeline,
    /// Each series' rank in each category, first at the top, joined by
    /// curves (d3's `curveBumpX`): who passed whom.
    Bump,
    /// Each category a column as wide as its total, split by the series'
    /// shares of it (a mosaic, a Mekko): two ways a whole divides at once.
    Marimekko,
    /// Each category's [`ohlc`](Series::ohlc) of the first series: a body
    /// from open to close, rising and falling in two colours, a wick from
    /// low to high.
    Candlestick,
}

/// Which values a [`chart`] writes beside its marks. The rest are read
/// from the axis, the readout and assistive technology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueLabels {
    /// Where they fit and help: one series' bars each, a stack's total, a
    /// line's last value (each line's, unless they crowd).
    #[default]
    Auto,
    /// Every bar's or stack's, and each line's last.
    All,
    None,
}

/// One series of a [`chart`]: a value per category (`NAN` for none: a gap
/// in a line, no bar).
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<f32>,
    /// Its own colour, in light and dark; else the accent for one series,
    /// and the categorical palette's next for more.
    pub color: Option<Rgba>,
    /// Its own colour in the dark appearance, where that is not `color`.
    pub dark: Option<Rgba>,
    /// Where each value is across a [`ChartKind::Scatter`].
    pub x: Option<Vec<f32>>,
    /// Each value's size, on a [`ChartKind::Scatter`]: a bubble chart.
    pub sizes: Option<Vec<f32>>,
    /// Each category's values, for a [`ChartKind::BoxPlot`].
    pub samples: Option<Vec<Vec<f32>>>,
    /// Where each value's span ends, for [`ChartKind::RangeBars`]; it starts
    /// at the value.
    pub ends: Option<Vec<f32>>,
    /// A band about each value, low and high, shaded under a
    /// [`ChartKind::Lines`]' line: a confidence interval, a forecast's
    /// range.
    pub band: Option<(Vec<f32>, Vec<f32>)>,
    /// Each category's open, high, low and close, for a
    /// [`ChartKind::Candlestick`].
    pub ohlc: Option<Vec<[f32; 4]>>,
}

impl Series {
    pub fn new(name: impl Into<String>, values: impl Into<Vec<f32>>) -> Self {
        Self {
            name: name.into(),
            values: values.into(),
            color: None,
            dark: None,
            x: None,
            sizes: None,
            samples: None,
            ends: None,
            band: None,
            ohlc: None,
        }
    }

    /// Prices `(open, high, low, close)`, for a [`ChartKind::Candlestick`];
    /// its [`values`](Self::values) are the closes.
    pub fn ohlc(name: impl Into<String>, prices: &[(f32, f32, f32, f32)]) -> Self {
        Self {
            ohlc: Some(prices.iter().map(|p| [p.0, p.1, p.2, p.3]).collect()),
            ..Self::new(name, prices.iter().map(|p| p.3).collect::<Vec<_>>())
        }
    }

    /// Spans `(start, end)`, for [`ChartKind::RangeBars`].
    pub fn spans(name: impl Into<String>, spans: &[(f32, f32)]) -> Self {
        Self {
            ends: Some(spans.iter().map(|s| s.1).collect()),
            ..Self::new(name, spans.iter().map(|s| s.0).collect::<Vec<_>>())
        }
    }

    /// A band from `lows` to `highs` about the values (see
    /// [`band`](Self::band)).
    pub fn with_band(mut self, lows: impl Into<Vec<f32>>, highs: impl Into<Vec<f32>>) -> Self {
        self.band = Some((lows.into(), highs.into()));
        self
    }

    /// Bubbles `(x, y, size)`, for a [`ChartKind::Scatter`].
    pub fn bubbles(name: impl Into<String>, bubbles: &[(f32, f32, f32)]) -> Self {
        Self {
            x: Some(bubbles.iter().map(|b| b.0).collect()),
            sizes: Some(bubbles.iter().map(|b| b.2).collect()),
            ..Self::new(name, bubbles.iter().map(|b| b.1).collect::<Vec<_>>())
        }
    }

    /// Each category's values, for a [`ChartKind::BoxPlot`]; its
    /// [`values`](Self::values) are their medians.
    pub fn samples(name: impl Into<String>, samples: Vec<Vec<f32>>) -> Self {
        let medians = samples
            .iter()
            .map(|s| more::stats(s).map_or(f32::NAN, |b| b.median))
            .collect::<Vec<_>>();
        Self {
            samples: Some(samples),
            ..Self::new(name, medians)
        }
    }

    /// Points `(x, y)`, for a [`ChartKind::Scatter`].
    pub fn points(name: impl Into<String>, points: &[(f32, f32)]) -> Self {
        Self {
            x: Some(points.iter().map(|p| p.0).collect()),
            ..Self::new(name, points.iter().map(|p| p.1).collect::<Vec<_>>())
        }
    }

    pub fn color(mut self, c: Rgba) -> Self {
        self.color = Some(c);
        self.dark = None;
        self
    }

    /// Its own colour in each appearance.
    pub fn colors(mut self, light: Rgba, dark: Rgba) -> Self {
        self.color = Some(light);
        self.dark = Some(dark);
        self
    }
}

/// Where a stack's parts start: d3's stack offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StackOffset {
    /// From zero, the positive up and the negative down
    /// (`stackOffsetDiverging`).
    #[default]
    Diverging,
    /// Each category's parts as shares of its whole, to 100%
    /// (`stackOffsetExpand`).
    Expand,
    /// Around a middle that moves as little as it can between categories
    /// (`stackOffsetWiggle`): a streamgraph's.
    Wiggle,
    /// Centred on zero (`stackOffsetSilhouette`).
    Silhouette,
}

/// How a [`chart`] looks. `ChartStyle::default()` is bars 160 pixels tall,
/// as wide as their parent.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartStyle {
    pub kind: ChartKind,
    /// Wide, axis included; `None`: as wide as its parent (bars; lines,
    /// areas and scatter plots, drawn to a width, take 320).
    pub width: Option<f32>,
    /// Tall, axis and labels included; a donut's diameter.
    pub height: f32,
    /// About how many gridlines (d3's tick count); 0: one per 32 pixels.
    pub ticks: usize,
    /// After each value read out or labelled (not on the axis).
    pub unit: String,
    pub value_labels: ValueLabels,
    /// Lines: one line's area shaded down to zero, or the axis's bottom.
    pub area: bool,
    /// Lines: the scale from zero, as bars' always is.
    pub zero: bool,
    /// Bars grow in (at once under reduced motion).
    pub animate: bool,
    /// What the chart is drawn on: the ring that keeps a dot clear of the
    /// lines it crosses is this colour.
    pub surface: Token,
    /// How lines and areas go from point to point.
    pub curve: super::Curve,
    /// Where stacked bars' and areas' parts start.
    pub offset: StackOffset,
    /// A donut's hole, as a share of its radius: 0 is a pie.
    pub hole: f32,
    /// The value scale from and to these (rounded out), rather than the
    /// values' own: several charts on one scale.
    pub range: Option<(f32, f32)>,
    /// A [`ChartKind::Calendar`]'s first day's weekday, 0 for Monday.
    pub first_weekday: usize,
}

impl Default for ChartStyle {
    fn default() -> Self {
        Self {
            kind: ChartKind::Bars,
            width: None,
            height: 160.0,
            ticks: 0,
            unit: String::new(),
            value_labels: ValueLabels::Auto,
            area: true,
            zero: false,
            animate: true,
            surface: Token::Surface,
            curve: super::Curve::Smooth,
            offset: StackOffset::Diverging,
            hole: 0.62,
            range: None,
            first_weekday: 0,
        }
    }
}

/// A [`chart`]: its node, and what [`interact`](Self::interact) needs.
#[derive(Clone)]
pub struct Chart {
    pub node: NodeId,
    inner: Rc<Inner>,
}

struct Inner {
    categories: Vec<String>,
    series: Vec<Series>,
    paints: Vec<Paint>,
    unit: String,
    kind: ChartKind,
    /// A target per category (per point, on a scatter plot; per slice, the
    /// key's items, on a donut).
    columns: Vec<NodeId>,
    place: Place,
    tip: NodeId,
    shown: Cell<Option<usize>>,
    /// The charts a chart of charts is made of.
    parts: Vec<Chart>,
}

/// Where a target's readout goes, and what else shows with it.
enum Place {
    /// Beside a category across the plot: past a bar's band (`half` of a
    /// step), or by a line's point, with a hairline there and a dot on each
    /// series at `dots_y` (pixels down).
    Across {
        centres: Vec<f32>,
        half: f32,
        area_width: Option<f32>,
        crosshair: Option<NodeId>,
        dots: Vec<NodeId>,
        dots_y: Vec<Vec<Option<f32>>>,
    },
    /// Past a row's bars: its middle in pixels down, its end across.
    Rows { mid: Vec<f32>, ends: Vec<f32> },
    /// By a point: series, index, across, pixels down.
    Points { at: Vec<(usize, usize, f32, f32)> },
    /// By a mark spanning `(left, right)` across (fractions) and `top`
    /// pixels down, with a readout written ahead.
    At {
        at: Vec<(f32, f32, f32)>,
        notes: Vec<Note>,
    },
    /// Round a middle: the readout beside the ring, a dot on each series
    /// where it crosses the axis shown (`at`, pixels in the ring).
    Radial {
        ring: NodeId,
        size: f32,
        radius: f32,
        dots: Vec<NodeId>,
        at: Vec<Vec<Option<(f32, f32)>>>,
    },
    /// Categories each of many marks (a waffle's squares): the one shown
    /// raised, the rest dimmed, a readout written ahead by `at`.
    Groups {
        members: Vec<Vec<NodeId>>,
        at: Vec<(f32, f32, f32)>,
        notes: Vec<Note>,
    },
    /// A slice raised, the rest dimmed, its value in the middle.
    Donut {
        ring: NodeId,
        slices: Vec<NodeId>,
        values: Vec<f32>,
        centre: NodeId,
        value: NodeId,
        caption: NodeId,
        /// Each slice's start and end, as fractions of the way round.
        spans: Vec<(f32, f32)>,
        radii: (f32, f32),
    },
}

/// A readout written ahead: a heading, and rows of a key's colour (if
/// any), a value, and what it is.
#[derive(Debug, Clone, Default)]
struct Note {
    head: String,
    rows: Vec<(Option<Paint>, String, String)>,
}

/// Room over bars for their values, and under a plot for the categories.
pub(super) const BAR_TOP: f32 = 16.0;
pub(super) const BOTTOM: f32 = 20.0;

/// The categorical palette, light and dark: eight hues in an order whose
/// neighbours stay apart under colour blindness. Past eight they repeat;
/// fold the rest into "Other" before that.
const PALETTE: [(u32, u32); 8] = [
    (0x2a78d6, 0x3987e5),
    (0xeb6834, 0xd95926),
    (0x1baf7a, 0x199e70),
    (0xeda100, 0xc98500),
    (0xe87ba4, 0xd55181),
    (0x008300, 0x008300),
    (0x6250d6, 0x9085e9),
    (0xe34948, 0xe66767),
];

fn hex(h: u32) -> Rgba {
    let c = |s: u32| ((h >> s) & 0xff) as f32 / 255.0;
    [c(16), c(8), c(0), 1.0]
}

/// A series' colour: the accent's token, or a light and a dark.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Paint {
    Token(Token),
    Pair(Rgba, Rgba),
}

impl Paint {
    fn of(series: &[Series], i: usize) -> Paint {
        match series[i].color {
            Some(c) => Paint::Pair(c, series[i].dark.unwrap_or(c)),
            None if series.len() == 1 => Paint::Token(Token::Accent),
            None => {
                let (l, d) = PALETTE[i % PALETTE.len()];
                Paint::Pair(hex(l), hex(d))
            }
        }
    }

    /// Gives `node`'s `prop` this colour, following the appearance.
    fn apply(self, ui: &mut Ui, node: NodeId, prop: &str) {
        match self {
            Paint::Token(t) => ui.token_style(node, &[(prop, t)]),
            Paint::Pair(l, d) => {
                ui.appearance_style(
                    node,
                    Appearance::Light,
                    &format!("{prop}: {}", css_color(l)),
                );
                ui.appearance_style(node, Appearance::Dark, &format!("{prop}: {}", css_color(d)));
            }
        }
    }
}

/// A style from CSS declarations made at run time.
fn css(decls: &str) -> crate::Style {
    let mut st = style! {};
    for d in decls.split(';').filter(|d| !d.trim().is_empty()) {
        if let Some((n, v)) = d.split_once(':') {
            crate::css::apply(&mut st, n.trim(), v.trim());
        }
    }
    st
}

fn hide(ui: &mut Ui, n: NodeId) {
    ui.semantics_mut(n).hidden = true;
}

/// `v` as the axis says it: `decimals` places of it over `1000^k`, with
/// that power's letter, and a true minus.
fn tick_label(v: f32, decimals: usize, k: usize) -> String {
    let n = v / 1000f32.powi(k as i32);
    let digits = format!("{:.decimals$}", n.abs());
    // (what rounds to 0 has no sign)
    let sign = if n < 0.0 && digits.chars().any(|c| ('1'..='9').contains(&c)) {
        "−"
    } else {
        ""
    };
    format!("{sign}{digits}{}", ["", "K", "M", "B"][k])
}

/// A value as a label says it: to two places, without trailing zeros, and
/// 12.9K from ten thousand.
pub(super) fn value_label(v: f32, unit: &str) -> String {
    let a = v.abs();
    let (n, suffix) = match a {
        a if a >= 1e9 => (a / 1e9, "B"),
        a if a >= 1e6 => (a / 1e6, "M"),
        a if a >= 1e4 => (a / 1e3, "K"),
        _ => (a, ""),
    };
    let places = if suffix.is_empty() { 2 } else { 1 };
    let mut s = format!("{n:.places$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    let sign = if v < 0.0 && s != "0" { "−" } else { "" };
    format!("{sign}{s}{suffix}{unit}")
}

/// About how wide `s` is at 10 or 11 pixels: room for it.
fn text_width(s: &str, size: f32) -> f32 {
    s.chars().count() as f32 * size * 0.6
}

/// A chart of `series` over `categories` under `parent`, named `label`:
/// bars, stacked bars, lines, stacked areas, bars across, a scatter plot or
/// a donut (see [`ChartKind`]), on a scale from round number to round
/// number with gridlines at its ticks, the categories along the bottom
/// (down the left, for bars across), and a legend over it for two or more
/// series. To assistive technology a list named for its values, an item
/// per category (per point, per slice) with each series' value there.
///
/// ```
/// use threers_ui::charts::{chart, ChartKind, ChartStyle, Series};
/// use threers_ui::{FixedWidthText, Ui};
///
/// let mut ui = Ui::new();
/// let root = ui.root();
/// let style = ChartStyle { kind: ChartKind::Lines, width: Some(360.0), ..Default::default() };
/// let c = chart(
///     &mut ui,
///     root,
///     "Visitors",
///     &["Jan", "Feb", "Mar"],
///     &[Series::new("Web", [120.0, 180.0, 150.0]), Series::new("App", [80.0, 95.0, 140.0])],
///     &style,
/// );
/// ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
/// # let _ = c;
/// ```
pub fn chart(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    match st.kind {
        ChartKind::HorizontalBars => {
            return horizontal_bars(ui, parent, label, categories, series, st)
        }
        ChartKind::Donut => return donut(ui, parent, label, categories, series, st),
        ChartKind::Heatmap => return more::heatmap(ui, parent, label, categories, series, st),
        ChartKind::Histogram => return more::histogram(ui, parent, label, series, st),
        ChartKind::Waterfall => return more::waterfall(ui, parent, label, categories, series, st),
        ChartKind::BoxPlot => return more::box_plot(ui, parent, label, categories, series, st),
        ChartKind::Dumbbell => return more::dumbbell(ui, parent, label, categories, series, st),
        ChartKind::Treemap => return more::treemap(ui, parent, label, categories, series, st),
        ChartKind::Funnel => return more::funnel(ui, parent, label, categories, series, st),
        ChartKind::Bullet => return more::bullet(ui, parent, label, categories, series, st),
        ChartKind::Radar => return more::radar(ui, parent, label, categories, series, st),
        ChartKind::RangeBars => return more::range_bars(ui, parent, label, categories, series, st),
        ChartKind::Waffle => return more::waffle(ui, parent, label, categories, series, st),
        ChartKind::Calendar => return more::calendar(ui, parent, label, categories, series, st),
        ChartKind::Rose => return more::rose(ui, parent, label, categories, series, st),
        ChartKind::Slope => return more::slope(ui, parent, label, categories, series, st),
        ChartKind::SmallMultiples => {
            return more::small_multiples(ui, parent, label, categories, series, st)
        }
        ChartKind::Violin => return more::violin(ui, parent, label, categories, series, st),
        ChartKind::Beeswarm => return more::beeswarm(ui, parent, label, categories, series, st),
        ChartKind::Ridgeline => return more::ridgeline(ui, parent, label, categories, series, st),
        ChartKind::Bump => return more::bump(ui, parent, label, categories, series, st),
        ChartKind::Marimekko => return more::marimekko(ui, parent, label, categories, series, st),
        ChartKind::Candlestick => {
            return more::candlestick(ui, parent, label, categories, series, st)
        }
        _ => {}
    }
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let kind = st.kind;
    let scatter = kind == ChartKind::Scatter;
    let areas = matches!(kind, ChartKind::StackedArea | ChartKind::Streamgraph);
    let pointwise = kind == ChartKind::Lines || areas;
    let xy = pointwise || scatter;
    let stacked = kind == ChartKind::StackedBars || areas;
    let offset = match (kind, st.offset) {
        (ChartKind::Streamgraph, StackOffset::Diverging) => StackOffset::Wiggle,
        (_, o) if stacked => o,
        _ => StackOffset::Diverging,
    };
    // (a stack around a moving middle has no values to read up its axis)
    let floating = matches!(offset, StackOffset::Wiggle | StackOffset::Silhouette);
    let expand = offset == StackOffset::Expand;
    let width = st.width.or(xy.then_some(320.0));
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let value = |s: usize, i: usize| value_of(series, s, i);
    let x_of = |s: usize, i: usize| {
        series[s]
            .x
            .as_ref()
            .and_then(|x| x.get(i).copied())
            .filter(|v| v.is_finite())
    };

    let node = frame(ui, parent, width, false);
    let said = if scatter {
        // Each series' points by where they are across.
        let parts: Vec<String> = series
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let points: Vec<(String, f32)> = (0..s.values.len())
                    .filter_map(|i| Some((value_label(x_of(k, i)?, ""), value(k, i)?)))
                    .collect();
                summary(&s.name, &points)
            })
            .collect();
        format!("{label}. {}", parts.join(" "))
    } else {
        said_of(label, &categories, series)
    };
    ui.set_semantics(node, Semantics::new(Role::List).label(said));
    let key = match kind {
        ChartKind::Lines => Key::Line,
        ChartKind::Scatter => Key::Dot,
        _ => Key::Square,
    };
    legend(ui, node, series, &paints, key);

    // The values' extent: bars and stacks from zero.
    let stack = stack_of(series, n, offset);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (k, s) in series.iter().enumerate() {
        for i in 0..s.values.len().max(n) {
            let (a, b) = if stacked {
                match stack[k].get(i).copied().flatten() {
                    Some(r) => r,
                    None => continue,
                }
            } else {
                match value(k, i) {
                    Some(v) => (v, v),
                    None => continue,
                }
            };
            (lo, hi) = (lo.min(a.min(b)), hi.max(a.max(b)));
            // (a line's band is on the scale too)
            if let Some((l, u)) = &s.band {
                for b in [l.get(i), u.get(i)]
                    .into_iter()
                    .flatten()
                    .filter(|v| v.is_finite())
                {
                    (lo, hi) = (lo.min(*b), hi.max(*b));
                }
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    if let Some((a, b)) = st.range {
        (lo, hi) = (a.min(b), a.max(b));
    }
    if (!xy || st.zero || areas) && !floating {
        (lo, hi) = (lo.min(0.0), hi.max(0.0));
    }
    if hi - lo < 1e-6 {
        (lo, hi) = if lo == 0.0 {
            (0.0, 1.0)
        } else {
            (lo - 1.0, hi + 1.0)
        };
    }

    let labels_on = st.value_labels != ValueLabels::None;
    let h = st.height;
    let top = if !xy && labels_on { BAR_TOP } else { 8.0 };
    let bottom = if scatter || categories.iter().any(|c| !c.is_empty()) {
        BOTTOM
    } else {
        6.0
    };
    let count = if st.ticks == 0 {
        ((h - top - bottom) / 32.0).round().max(2.0) as usize
    } else {
        st.ticks
    };
    let y = if floating {
        ScaleLinear::new([lo, hi], [h - bottom, top])
    } else {
        ScaleLinear::new([lo, hi], [h - bottom, top]).nice(count)
    };
    let ticks = if floating { vec![] } else { y.ticks(count) };
    let tick_text: Vec<String> = if expand {
        let pct: Vec<f32> = ticks.iter().map(|t| (t * 100.0).round()).collect();
        tick_texts(&pct)
            .into_iter()
            .map(|t| format!("{t}%"))
            .collect()
    } else {
        tick_texts(&ticks)
    };
    let left = tick_text
        .iter()
        .map(|t| text_width(t, 10.0))
        .fold(0.0, f32::max)
        + 10.0;

    // Each line's last value, at its end, unless two would touch.
    let ends: Vec<(usize, f32, String)> = if kind == ChartKind::Lines && labels_on {
        let mut e: Vec<(usize, f32, String)> = (0..series.len())
            .filter_map(|s| {
                let last = (0..n).rev().find_map(|i| value(s, i))?;
                Some((s, y.get(last), value_label(last, &st.unit)))
            })
            .collect();
        e.sort_by(|a, b| a.1.total_cmp(&b.1));
        let crowded = e.windows(2).any(|w| w[1].1 - w[0].1 < 13.0);
        let auto_ok = series.len() <= 4 && !crowded;
        if (st.value_labels == ValueLabels::All && !crowded) || auto_ok {
            e
        } else {
            vec![]
        }
    } else {
        vec![]
    };
    let right = if !ends.is_empty() {
        ends.iter()
            .map(|e| text_width(&e.2, 10.0))
            .fold(0.0, f32::max)
            + 8.0
    } else if xy {
        8.0
    } else {
        4.0
    };

    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(h);
        s.width = width.map_or(Length::Percent(100.0), Length::Px);
    });
    // Gridlines at the ticks, the values beside them.
    for (t, text) in ticks.iter().zip(&tick_text) {
        let at = y.get(*t).round();
        let line = ui.add_box(
            plot,
            css(&format!(
                "position: absolute; height: 1px; left: {left}px; right: {right}px; top: {at}px"
            )),
        );
        ui.token_style(line, &[("background", Token::Separator)]);
        hide(ui, line);
        let tick = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 10px; text-align: right; top: {}px; width: {}px", at - 6.0, left - 6.0)));
        ui.token_style(tick, &[("color", Token::SecondaryText)]);
        ui.add_text(tick, text.as_str());
        hide(ui, tick);
    }
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    let area_width = width.map(|w| w - left - right);
    let pct = |f: f32| Length::Percent(f * 100.0);

    // A scatter plot's other axis: across, as the values' is up.
    let xs = scatter.then(|| {
        let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
        for (k, s) in series.iter().enumerate() {
            for i in 0..s.values.len() {
                if let (Some(x), Some(_)) = (x_of(k, i), value(k, i)) {
                    (a, b) = (a.min(x), b.max(x));
                }
            }
        }
        if !a.is_finite() {
            (a, b) = (0.0, 1.0);
        }
        if b - a < 1e-6 {
            (a, b) = (a - 1.0, b + 1.0);
        }
        let count = (area_width.unwrap_or(320.0) / 70.0).round().max(2.0) as usize;
        let xs = ScaleLinear::new([a, b], [0.0, 1.0]).nice(count);
        let ticks = xs.ticks(count);
        for (t, text) in ticks.iter().zip(tick_texts(&ticks)) {
            let at = xs.get(*t);
            let line = ui.add_box(area, css(&format!("position: absolute; width: 1px; top: {top}px; height: {}px", h - top - bottom)));
            ui.update_style(line, |s| s.left = pct(at));
            ui.token_style(line, &[("background", Token::Separator)]);
            hide(ui, line);
            let tick = ui.add_box(area, css(&format!("position: absolute; width: 60px; font-size: 10px; text-align: center; top: {}px", h - bottom + 5.0)));
            ui.update_style(tick, |s| s.left = Length::PercentPlus(at * 100.0, -30.0));
            ui.token_style(tick, &[("color", Token::SecondaryText)]);
            ui.add_text(tick, text);
            hide(ui, tick);
        }
        xs
    });

    // The marks, under the targets; said by them, not seen.
    let marks = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; },
    );
    hide(ui, marks);

    // Where each category sits across the plot.
    let band = ScaleBand::new(n, [0.0, 1.0])
        .padding_inner(0.25)
        .padding_outer(0.12);
    let centres: Vec<f32> = (0..n)
        .map(|i| {
            if !pointwise {
                band.get(i) + band.bandwidth() / 2.0
            } else if n == 1 {
                0.5
            } else {
                i as f32 / (n - 1) as f32
            }
        })
        .collect();
    // (between two points of a line, or a band and its gap)
    let pitch = if pointwise {
        1.0 / (n.max(2) - 1) as f32
    } else {
        band.step()
    };

    // The categories along the bottom: every one that has room.
    if !scatter {
        let room = area_width.unwrap_or(320.0) * pitch;
        let widest = categories
            .iter()
            .map(|c| text_width(c, 10.0))
            .fold(0.0, f32::max);
        let every = ((widest + 8.0) / room.max(1.0)).ceil().max(1.0) as usize;
        for (i, c) in categories.iter().enumerate() {
            if c.is_empty() || i % every != 0 {
                continue;
            }
            let b = ui.add_box(
                marks,
                css(&format!(
                    "position: absolute; font-size: 10px; text-align: center; top: {}px",
                    h - bottom + 5.0
                )),
            );
            let span = pitch * every as f32;
            ui.update_style(b, |s| {
                s.left = pct(centres[i] - span / 2.0);
                s.width = pct(span);
            });
            ui.token_style(b, &[("color", Token::SecondaryText)]);
            ui.add_text(b, c.as_str());
        }
    }

    let [d0, d1] = y.domain();
    let zero = y.get(0.0f32.clamp(d0, d1)).round();
    let aw = area_width.unwrap_or(0.0);
    match kind {
        ChartKind::Lines => draw_lines(ui, marks, aw, h, series, &paints, &y, &centres, st, zero),
        ChartKind::StackedArea | ChartKind::Streamgraph => {
            draw_areas(ui, marks, aw, h, &stack, &paints, &y, &centres, st)
        }
        ChartKind::Scatter => {}
        _ => {
            let slot = area_width.map(|w| w * band.bandwidth() / series.len().max(1) as f32);
            draw_bars(
                ui, marks, h, series, &paints, &y, &band, st, slot, &stack, expand,
            )
        }
    }
    // The baseline, over the bars' feet.
    if (!xy || areas || (d0 < 0.0 && d1 > 0.0)) && !floating {
        let base = ui.add_box(
            plot,
            css(&format!(
                "position: absolute; height: 1px; left: {left}px; right: {right}px; top: {zero}px"
            )),
        );
        ui.token_style(base, &[("background", Token::Track)]);
        hide(ui, base);
    }
    for (_, at, text) in &ends {
        let b = ui.add_box(
            plot,
            css(&format!(
                "position: absolute; font-size: 10px; right: 0px; top: {}px; width: {}px",
                at - 6.0,
                right - 6.0
            )),
        );
        ui.token_style(b, &[("color", Token::Text)]);
        ui.add_text(b, text.as_str());
        hide(ui, b);
    }

    // A dot per series and a hairline, where the pointer is on a line.
    let mut dots = vec![];
    let crosshair = pointwise.then(|| {
        let c = ui.add_box(
            marks,
            css(&format!(
                "position: absolute; width: 1px; top: {top}px; height: {}px",
                h - top - bottom
            )),
        );
        ui.token_style(c, &[("background", Token::Track)]);
        ui.update_style(c, |s| s.display = Display::None);
        for p in &paints {
            dots.push(dot(ui, marks, *p, st.surface));
        }
        c
    });
    let dots_y: Vec<Vec<Option<f32>>> = (0..series.len())
        .map(|k| {
            (0..n)
                .map(|i| match kind {
                    ChartKind::StackedArea | ChartKind::Streamgraph => {
                        stack[k][i].map(|r| y.get(r.1))
                    }
                    _ => value(k, i).map(|v| y.get(v)),
                })
                .collect()
        })
        .collect();

    let mut columns = vec![];
    let place = if let Some(xs) = &xs {
        // A target per point, in order across, bigger than its dot.
        let mut at: Vec<(usize, usize, f32, f32)> = vec![];
        for (k, s) in series.iter().enumerate() {
            for i in 0..s.values.len() {
                if let (Some(x), Some(v)) = (x_of(k, i), value(k, i)) {
                    at.push((k, i, xs.get(x), y.get(v)));
                }
            }
        }
        at.sort_by(|a, b| a.2.total_cmp(&b.2));
        // A bubble's area its size: radius by the square root, the biggest
        // 18 pixels across its middle (d3's `scaleSqrt`).
        let size_of = |k: usize, i: usize| {
            series[k]
                .sizes
                .as_ref()
                .and_then(|s| s.get(i).copied())
                .filter(|v| v.is_finite() && *v > 0.0)
        };
        let biggest = at
            .iter()
            .filter_map(|&(k, i, _, _)| size_of(k, i))
            .fold(0.0f32, f32::max);
        let radius = |k: usize, i: usize| match size_of(k, i) {
            Some(v) if biggest > 0.0 => {
                threers_math::ScalePow::new([0.0, biggest], [0.0, 18.0], 0.5)
                    .get(v)
                    .max(3.0)
            }
            _ => 4.0,
        };
        for (j, &(k, i, x, yy)) in at.iter().enumerate() {
            let r = radius(k, i);
            let reach = (r + 6.0).max(10.0);
            let t = ui.add_box(area, style! { position: absolute; });
            ui.update_style(t, |s| {
                s.left = Length::PercentPlus(x * 100.0, -reach);
                s.top = Length::Px(yy - reach);
                s.width = Length::Px(2.0 * reach);
                s.height = Length::Px(2.0 * reach);
                s.border_radius = Length::Px(reach);
            });
            ui.set_hover_style(t, "background: rgba(128, 128, 128, 0.22)");
            ui.focus_visible_style(t, "background: rgba(128, 128, 128, 0.28)");
            let d = dot(ui, t, paints[k], st.surface);
            let bubble = size_of(k, i).is_some();
            ui.update_style(d, |s| {
                s.display = Display::Block;
                s.width = Length::Px(2.0 * r);
                s.height = Length::Px(2.0 * r);
                s.border_radius = Length::Px(r + 2.0);
                s.left = Length::Px(reach - r - 2.0);
                s.top = Length::Px(reach - r - 2.0);
                // (bubbles overlap: see through them)
                s.opacity = if bubble { 0.72 } else { 0.9 };
            });
            hide(ui, d);
            let name = match (categories.get(i).filter(|c| !c.is_empty()), series.len()) {
                (Some(c), 1) => c.clone(),
                (Some(c), _) => format!("{c}, {}", series[k].name),
                (None, _) => series[k].name.clone(),
            };
            let xv = x_of(k, i).unwrap_or(0.0);
            let yv = value(k, i).unwrap_or(0.0);
            ui.set_semantics(
                t,
                Semantics::new(Role::ListItem)
                    .label(format!(
                        "{name}: {}, {}",
                        value_label(xv, ""),
                        value_label(yv, &st.unit)
                    ))
                    .tab_index(if j == 0 { 0 } else { -1 }),
            );
            columns.push(t);
        }
        Place::Points { at }
    } else {
        // A target per category, over everything: a whole step wide, the
        // plot's height, so the pointer need not find a thin mark.
        for (i, &centre) in centres.iter().enumerate() {
            let c = ui.add_box(
                area,
                style! { position: absolute; top: 0px; bottom: 0px; border-radius: 4px; },
            );
            ui.update_style(c, |s| {
                s.left = pct(centre - pitch / 2.0);
                s.width = pct(pitch);
            });
            if !pointwise {
                ui.set_hover_style(c, "background: rgba(128, 128, 128, 0.10)");
            }
            ui.focus_visible_style(c, "background: rgba(128, 128, 128, 0.14)");
            ui.set_semantics(
                c,
                Semantics::new(Role::ListItem)
                    .label(item_name(&categories, series, i, &st.unit))
                    .tab_index(if i == 0 { 0 } else { -1 }),
            );
            columns.push(c);
        }
        Place::Across {
            centres,
            half: if pointwise { 0.0 } else { pitch / 2.0 },
            area_width,
            crosshair,
            dots,
            dots_y,
        }
    };

    let tip = readout(ui, area, top);
    Chart {
        node,
        inner: Rc::new(Inner {
            categories,
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind,
            columns,
            place,
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

/// How many categories: the most values any series has, or names given.
fn count_of(categories: &[&str], series: &[Series]) -> usize {
    series
        .iter()
        .map(|s| s.values.len())
        .max()
        .unwrap_or(0)
        .max(categories.len())
}

fn names(categories: &[&str], n: usize) -> Vec<String> {
    (0..n)
        .map(|i| categories.get(i).map_or(String::new(), |c| c.to_string()))
        .collect()
}

/// A band's low and high at one point, in pixels.
type Rung = ((f32, f32), (f32, f32));

fn finite_at(v: &[f32], i: usize) -> Option<f32> {
    v.get(i).copied().filter(|v| v.is_finite())
}

fn value_of(series: &[Series], s: usize, i: usize) -> Option<f32> {
    series[s].values.get(i).copied().filter(|v| v.is_finite())
}

/// The chart's box: a column, drawn left to right whichever way words read.
fn frame(ui: &mut Ui, parent: NodeId, width: Option<f32>, row: bool) -> NodeId {
    let node = ui.add_box(
        parent,
        style! { display: flex; flex-direction: column; gap: 8px; flex-shrink: 0; },
    );
    ui.update_style(node, |s| {
        s.direction = Some(crate::environment::LayoutDirection::LeftToRight);
        if row {
            s.flex_direction = crate::FlexDirection::Row;
            s.align_items = crate::AlignItems::Center;
            s.gap = 20.0;
        }
        if let Some(w) = width {
            s.width = Length::Px(w);
        }
    });
    node
}

/// What a chart over categories says: one series' values and their
/// highest and lowest, or each series' so.
fn said_of(label: &str, categories: &[String], series: &[Series]) -> String {
    let points = |k: usize| -> Vec<(String, f32)> {
        (0..categories.len())
            .filter_map(|i| value_of(series, k, i).map(|v| (categories[i].clone(), v)))
            .collect()
    };
    if series.len() == 1 {
        summary(label, &points(0))
    } else {
        let parts: Vec<String> = (0..series.len())
            .map(|k| summary(&series[k].name, &points(k)))
            .collect();
        format!("{label}. {}", parts.join(" "))
    }
}

/// A category's item, to assistive technology: its name and each series'
/// value there.
fn item_name(categories: &[String], series: &[Series], i: usize, unit: &str) -> String {
    let said: Vec<String> = (0..series.len())
        .filter_map(|k| {
            let v = value_label(value_of(series, k, i)?, unit);
            Some(if series.len() == 1 {
                v
            } else {
                format!("{} {v}", series[k].name)
            })
        })
        .collect();
    match (categories[i].is_empty(), series.len()) {
        (true, _) => said.join(", "),
        (false, 1) => format!("{}, {}", categories[i], said.join(", ")),
        (false, _) => format!("{}: {}", categories[i], said.join(", ")),
    }
}

/// A legend key's shape: the mark it stands for.
#[derive(Clone, Copy, PartialEq)]
enum Key {
    Square,
    Line,
    Dot,
}

/// A key per series, for two or more.
fn legend(ui: &mut Ui, node: NodeId, series: &[Series], paints: &[Paint], key: Key) {
    if series.len() < 2 {
        return;
    }
    let legend = ui.add_box(
        node,
        style! { display: flex; flex-wrap: wrap; gap: 4px 14px; font-size: 11px; },
    );
    hide(ui, legend);
    for (s, paint) in series.iter().zip(paints) {
        let item = ui.add_box(
            legend,
            style! { display: flex; align-items: center; gap: 6px; },
        );
        let k = match key {
            Key::Line => ui.add_box(
                item,
                style! { width: 14px; height: 2px; border-radius: 1px; },
            ),
            Key::Square => ui.add_box(
                item,
                style! { width: 10px; height: 10px; border-radius: 2px; },
            ),
            Key::Dot => ui.add_box(
                item,
                style! { width: 8px; height: 8px; border-radius: 4px; },
            ),
        };
        paint.apply(ui, k, "background");
        let t = ui.add_box(item, style! {});
        ui.token_style(t, &[("color", Token::SecondaryText)]);
        ui.add_text(t, s.name.as_str());
    }
}

/// Ticks as an axis labels them: the places their step needs, and K, M or
/// B past a thousand.
fn tick_texts(ticks: &[f32]) -> Vec<String> {
    let step = match ticks[..] {
        [a, b, ..] => (b - a).abs(),
        _ => 1.0,
    };
    let biggest = ticks.iter().fold(0.0f32, |m, t| m.max(t.abs()));
    let k = if biggest >= 1000.0 {
        ((biggest.log10() / 3.0).floor() as usize).min(3)
    } else {
        0
    };
    let decimals = tick_decimals(step / 1000f32.powi(k as i32));
    ticks.iter().map(|&t| tick_label(t, decimals, k)).collect()
}

/// Each series' part of each category, from and to, stacked from where
/// `offset` says (d3's `stack` and its offsets). `None` where a series has
/// no value.
fn stack_of(series: &[Series], n: usize, offset: StackOffset) -> Vec<Vec<Option<(f32, f32)>>> {
    let m = series.len();
    let mut out = vec![vec![None; n]; m];
    let v = |k: usize, i: usize| value_of(series, k, i);
    if offset == StackOffset::Diverging {
        for i in 0..n {
            let (mut up, mut down) = (0.0f32, 0.0f32);
            for (k, row) in out.iter_mut().enumerate() {
                let Some(x) = v(k, i) else { continue };
                row[i] = Some(if x >= 0.0 {
                    up += x;
                    (up - x, up)
                } else {
                    down += x;
                    (down - x, down)
                });
            }
        }
        return out;
    }
    // The others stack the positive parts on a baseline per category.
    let part = |k: usize, i: usize| v(k, i).unwrap_or(0.0).max(0.0);
    let sum = |i: usize| (0..m).map(|k| part(k, i)).sum::<f32>();
    let mut base = vec![0.0f32; n];
    match offset {
        StackOffset::Silhouette => {
            for (i, b) in base.iter_mut().enumerate() {
                *b = -sum(i) / 2.0;
            }
        }
        StackOffset::Wiggle => {
            // Byron and Wattenberg: each step moves the baseline against the
            // weighted slopes of the layers over it.
            let mut y = 0.0f32;
            for (i, b) in base.iter_mut().enumerate().skip(1) {
                let (mut s1, mut s2) = (0.0f32, 0.0f32);
                for k in 0..m {
                    let (a, b) = (part(k, i), part(k, i - 1));
                    let mut s3 = (a - b) / 2.0;
                    for j in 0..k {
                        s3 += part(j, i) - part(j, i - 1);
                    }
                    s1 += a;
                    s2 += s3 * a;
                }
                if s1 > 0.0 {
                    y -= s2 / s1;
                }
                *b = y;
            }
        }
        _ => {}
    }
    for i in 0..n {
        let scale = if offset == StackOffset::Expand {
            let s = sum(i);
            if s > 0.0 {
                1.0 / s
            } else {
                0.0
            }
        } else {
            1.0
        };
        let mut at = base[i];
        for (k, row) in out.iter_mut().enumerate() {
            if v(k, i).is_none() {
                continue;
            }
            let x = part(k, i) * scale;
            row[i] = Some((at, at + x));
            at += x;
        }
    }
    out
}

/// A dot in a ring of the surface's colour, hidden until placed.
fn dot(ui: &mut Ui, parent: NodeId, paint: Paint, surface: Token) -> NodeId {
    let ring = ui.add_box(parent, style! { position: absolute; width: 8px; height: 8px; border-radius: 6px; border-width: 2px; });
    ui.token_style(ring, &[("border-color", surface)]);
    paint.apply(ui, ring, "background");
    ui.update_style(ring, |s| s.display = Display::None);
    ring
}

/// The readout, filled in when shown.
fn readout(ui: &mut Ui, parent: NodeId, top: f32) -> NodeId {
    let tip = ui.add_box(parent, style! { position: absolute; display: flex; flex-direction: column; gap: 3px; padding: 6px 9px; border-radius: 6px; font-size: 11px; white-space: nowrap; pointer-events: none; box-shadow: 0px 2px 8px rgba(0,0,0,0.25); });
    ui.token_style(
        tip,
        &[
            ("background", Token::Raised),
            ("color", Token::Text),
            ("border-color", Token::Border),
        ],
    );
    ui.update_style(tip, |s| {
        s.display = Display::None;
        s.top = Length::Px(top);
    });
    ui.defer(tip, i32::MAX - 2);
    hide(ui, tip);
    tip
}

/// Each series' band on those before it, filled, with a line of the
/// surface's colour along its top keeping it apart from the next; the
/// edges as `st.curve` goes.
#[allow(clippy::too_many_arguments)]
fn draw_areas(
    ui: &mut Ui,
    marks: NodeId,
    w: f32,
    h: f32,
    stack: &[Vec<Option<(f32, f32)>>],
    paints: &[Paint],
    y: &ScaleLinear,
    centres: &[f32],
    st: &ChartStyle,
) {
    use super::{backward, forward, pieces};
    let over = |w: f32, h: f32| super::over(w, h);
    let mut edges = vec![];
    for (k, row) in stack.iter().enumerate() {
        // (a category a series has no value in adds nothing to the stack:
        // its band is the one under it's top)
        let at = |i: usize, end: bool| {
            let v = row[i].map_or_else(
                || {
                    stack[..k]
                        .iter()
                        .rev()
                        .find_map(|r| r[i].map(|p| p.1))
                        .unwrap_or(0.0)
                },
                |p| if end { p.1 } else { p.0 },
            );
            (centres[i] * w, y.get(v))
        };
        let n = row.len();
        if n == 0 {
            continue;
        }
        let top: Vec<(f32, f32)> = (0..n).map(|i| at(i, true)).collect();
        let foot: Vec<(f32, f32)> = (0..n).map(|i| at(i, false)).collect();
        let (up, down) = (pieces(&top, st.curve), pieces(&foot, st.curve));
        let edge = forward(top[0], &up);
        let last = foot[n - 1];
        let d = format!(
            "{edge} L{:.2} {:.2}{} Z",
            last.0,
            last.1,
            backward(foot[0], &down)
        );
        let fill = ui.add_path(marks, over(w, h), vec![d], [0.0, 0.0, w, h], None, true);
        paints[k].apply(ui, fill, "color");
        ui.update_style(fill, |s| s.opacity = 0.85);
        edges.push(edge);
    }
    // The gaps between bands, over all of them.
    if edges.len() > 1 {
        edges.pop();
        let gap = ui.add_path(marks, over(w, h), edges, [0.0, 0.0, w, h], Some(1.5), false);
        ui.token_style(gap, &[("color", st.surface)]);
    }
}

/// Bars across: the categories down the left, the values along the
/// bottom.
fn horizontal_bars(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let value = |s: usize, i: usize| value_of(series, s, i);
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);

    let (mut lo, mut hi) = (0.0f32, 0.0f32);
    for k in 0..series.len() {
        for i in 0..n {
            if let Some(v) = value(k, i) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    if hi - lo < 1e-6 {
        hi = lo + 1.0;
    }
    let slots = series.len().max(1);
    let want = match st.value_labels {
        ValueLabels::None => false,
        ValueLabels::All => true,
        ValueLabels::Auto => slots == 1,
    };
    let left = (categories
        .iter()
        .map(|c| text_width(c, 11.0))
        .fold(0.0, f32::max)
        + 10.0)
        .min(160.0);
    let right = if want {
        (0..series.len())
            .flat_map(|k| (0..n).filter_map(move |i| value_of(series, k, i)))
            .map(|v| text_width(&value_label(v, ""), 10.0))
            .fold(0.0, f32::max)
            + 8.0
    } else {
        8.0
    };
    let (h, top, bottom) = (st.height, 4.0, BOTTOM);
    let area_width = st.width.map(|w| w - left - right);
    let count = area_width.map_or(5, |w| (w / 70.0).round().max(2.0) as usize);
    let count = if st.ticks == 0 { count } else { st.ticks };
    let x = ScaleLinear::new([lo, hi], [0.0, 1.0]).nice(count);
    let ticks = x.ticks(count);

    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(h);
        s.width = st.width.map_or(Length::Percent(100.0), Length::Px);
    });
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    for (t, text) in ticks.iter().zip(tick_texts(&ticks)) {
        let at = x.get(*t);
        let line = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 1px; top: {top}px; height: {}px",
                h - top - bottom
            )),
        );
        ui.update_style(line, |s| s.left = Length::Percent(at * 100.0));
        ui.token_style(line, &[("background", Token::Separator)]);
        hide(ui, line);
        let tick = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 60px; font-size: 10px; text-align: center; top: {}px",
                h - bottom + 5.0
            )),
        );
        ui.update_style(tick, |s| s.left = Length::PercentPlus(at * 100.0, -30.0));
        ui.token_style(tick, &[("color", Token::SecondaryText)]);
        ui.add_text(tick, text);
        hide(ui, tick);
    }
    let marks = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; },
    );
    hide(ui, marks);

    let rows = ScaleBand::new(n, [top, h - bottom])
        .padding_inner(0.25)
        .padding_outer(0.12);
    let gap = 2.0;
    let thick = ((rows.bandwidth() - gap * (slots - 1) as f32) / slots as f32)
        .min(if slots == 1 { 24.0 } else { 16.0 })
        .max(1.0);
    let group = thick * slots as f32 + gap * (slots - 1) as f32;
    let [d0, d1] = x.domain();
    let x0 = x.get(0.0f32.clamp(d0, d1));
    let (mut mid, mut ends) = (vec![], vec![]);
    for (i, c) in categories.iter().enumerate() {
        let y0 = rows.get(i) + (rows.bandwidth() - group) / 2.0;
        let centre = rows.get(i) + rows.bandwidth() / 2.0;
        mid.push(centre);
        let mut end = x0;
        for (k, paint) in paints.iter().enumerate() {
            let Some(v) = value(k, i) else { continue };
            let xv = x.get(v);
            end = end.max(xv);
            let at = y0 + k as f32 * (thick + gap);
            let corners = if v >= 0.0 {
                "0px 4px 4px 0px"
            } else {
                "4px 0px 0px 4px"
            };
            let bar = ui.add_box(
                marks,
                css(&format!(
                    "position: absolute; border-radius: {corners}; top: {at}px; height: {thick}px"
                )),
            );
            ui.update_style(bar, |s| {
                s.left = Length::Percent(x0.min(xv) * 100.0);
                s.width = Length::Percent((xv - x0).abs() * 100.0);
                s.min_width = Length::Px(1.0);
            });
            paint.apply(ui, bar, "background");
            if want {
                let l = ui.add_box(
                    marks,
                    css(&format!(
                        "position: absolute; font-size: 10px; top: {}px",
                        at + thick / 2.0 - 6.0
                    )),
                );
                ui.update_style(l, |s| {
                    if v >= 0.0 {
                        s.left = Length::PercentPlus(xv * 100.0, 4.0);
                    } else {
                        s.right = Length::PercentPlus((1.0 - xv) * 100.0, 4.0);
                    }
                });
                ui.token_style(l, &[("color", Token::SecondaryText)]);
                ui.add_text(l, value_label(v, ""));
            }
        }
        ends.push(end);
        let name = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 11px; text-align: right; white-space: nowrap; overflow: hidden; top: {}px; width: {}px", centre - 7.0, left - 8.0)));
        ui.token_style(name, &[("color", Token::SecondaryText)]);
        ui.add_text(name, c.as_str());
        hide(ui, name);
    }
    let base = ui.add_box(
        area,
        css(&format!(
            "position: absolute; width: 1px; top: {top}px; height: {}px",
            h - top - bottom
        )),
    );
    ui.update_style(base, |s| s.left = Length::Percent(x0 * 100.0));
    ui.token_style(base, &[("background", Token::Track)]);
    hide(ui, base);

    let mut columns = vec![];
    for i in 0..n {
        let c = ui.add_box(
            area,
            style! { position: absolute; left: -4px; right: 0px; border-radius: 4px; },
        );
        ui.update_style(c, |s| {
            s.top = Length::Px(rows.get(i) - (rows.step() - rows.bandwidth()) / 2.0);
            s.height = Length::Px(rows.step());
        });
        ui.set_hover_style(c, "background: rgba(128, 128, 128, 0.10)");
        ui.focus_visible_style(c, "background: rgba(128, 128, 128, 0.14)");
        ui.set_semantics(
            c,
            Semantics::new(Role::ListItem)
                .label(item_name(&categories, series, i, &st.unit))
                .tab_index(if i == 0 { 0 } else { -1 }),
        );
        columns.push(c);
    }
    let tip = readout(ui, area, top);
    Chart {
        node,
        inner: Rc::new(Inner {
            categories,
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind: st.kind,
            columns,
            place: Place::Rows { mid, ends },
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

/// A slice's colour: the palette's, in order, and grey for "Other".
fn slice_paint(i: usize, other: bool) -> Paint {
    if other {
        Paint::Pair(hex(0x9e9d98), hex(0x6f6e69))
    } else {
        let (l, d) = PALETTE[i % PALETTE.len()];
        Paint::Pair(hex(l), hex(d))
    }
}

/// SVG path data for a ring's slice from `a0` to `a1` (fractions of the
/// way round, clockwise from the top), between radii `r` and `big`, about
/// `(c, c)`.
fn sector(c: f32, big: f32, r: f32, a0: f32, a1: f32) -> String {
    let tau = std::f32::consts::TAU;
    let at = |rad: f32, a: f32| (c + rad * (a * tau).sin(), c - rad * (a * tau).cos());
    // A whole ring is two halves (an arc's ends cannot meet).
    if a1 - a0 >= 0.9999 {
        return format!(
            "{} {}",
            sector(c, big, r, a0, a0 + 0.5),
            sector(c, big, r, a0 + 0.5, a1.min(a0 + 1.0))
        );
    }
    let large = if a1 - a0 > 0.5 { 1 } else { 0 };
    let (o0, o1, i1, i0) = (at(big, a0), at(big, a1), at(r, a1), at(r, a0));
    format!(
        "M{:.2} {:.2} A{big:.2} {big:.2} 0 {large} 1 {:.2} {:.2} L{:.2} {:.2} A{r:.2} {r:.2} 0 {large} 0 {:.2} {:.2} Z",
        o0.0, o0.1, o1.0, o1.1, i1.0, i1.1, i0.0, i0.1
    )
}

/// A ring of the first series' values, a key beside it.
fn donut(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    let n = first.values.len().max(categories.len());
    let mut parts: Vec<(String, f32)> = (0..n)
        .map(|i| {
            let v = first
                .values
                .get(i)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0);
            (
                categories.get(i).map_or(String::new(), |c| c.to_string()),
                v.unwrap_or(0.0),
            )
        })
        .collect();
    // Past eight, the smallest folded into one: a ninth colour would not
    // read as different.
    let mut other = false;
    if parts.len() > 8 {
        let mut by: Vec<usize> = (0..parts.len()).collect();
        by.sort_by(|&a, &b| parts[b].1.total_cmp(&parts[a].1));
        let keep: Vec<usize> = {
            let mut k = by[..7].to_vec();
            k.sort();
            k
        };
        let rest: f32 = by[7..].iter().map(|&i| parts[i].1).sum();
        parts = keep.iter().map(|&i| parts[i].clone()).collect();
        parts.push((crate::i18n::word(crate::i18n::Word::ChartOther), rest));
        other = true;
    }
    let total: f32 = parts.iter().map(|p| p.1).sum();
    let names: Vec<String> = parts.iter().map(|p| p.0.clone()).collect();
    let values: Vec<f32> = parts.iter().map(|p| p.1).collect();
    let paints: Vec<Paint> = (0..parts.len())
        .map(|i| slice_paint(i, other && i == parts.len() - 1))
        .collect();

    let node = frame(ui, parent, st.width, true);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(summary(label, &parts)),
    );
    let d = st.height;
    let (big, r) = (d / 2.0, d / 2.0 * st.hole.clamp(0.0, 0.9));
    // A pie has no middle to write in: the total goes under it.
    let pie = st.hole < 0.35;
    let ring = ui.add_box(node, style! { position: relative; flex-shrink: 0; });
    ui.update_style(ring, |s| {
        s.width = Length::Px(d);
        s.height = Length::Px(if pie { d + 44.0 } else { d });
    });
    let pct_of = |v: f32| if total > 0.0 { v / total * 100.0 } else { 0.0 };
    // A gap of 2 pixels between slices, at the outer edge (d3's padAngle).
    let pad = 2.0 / (big * std::f32::consts::TAU);
    let (mut spans, mut slices) = (vec![], vec![]);
    let mut from = 0.0;
    for (i, &v) in values.iter().enumerate() {
        let to = if total > 0.0 { from + v / total } else { from };
        spans.push((from, to));
        let p = if to - from > pad * 2.0 && values.iter().filter(|v| **v > 0.0).count() > 1 {
            sector(big, big, r, from + pad / 2.0, to - pad / 2.0)
        } else {
            sector(big, big, r, from, to)
        };
        let s = ui.add_path(
            ring,
            super::over(d, d),
            vec![p],
            [0.0, 0.0, d, d],
            None,
            true,
        );
        paints[i].apply(ui, s, "color");
        hide(ui, s);
        slices.push(s);
        from = to;
    }
    // In the middle, the total; a slice's value and share while it shows.
    let centre = ui.add_box(ring, style! { position: absolute; top: 0px; left: 0px; right: 0px; bottom: 0px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 2px; pointer-events: none; });
    if pie {
        ui.update_style(centre, |s| {
            s.top = Length::Px(d + 4.0);
            s.bottom = Length::Px(0.0);
        });
    }
    hide(ui, centre);
    let value = ui.add_box(centre, style! { font-size: 20px; font-weight: 600; });
    ui.token_style(value, &[("color", Token::Text)]);
    let caption = ui.add_box(centre, style! { font-size: 11px; max-width: 80%; text-align: center; white-space: nowrap; overflow: hidden; });
    ui.token_style(caption, &[("color", Token::SecondaryText)]);

    // The key: a row per slice, the slice's target too.
    let key = ui.add_box(
        node,
        style! { display: flex; flex-direction: column; gap: 2px; font-size: 12px; },
    );
    let mut columns = vec![];
    for (i, (name, v)) in parts.iter().enumerate() {
        let item = ui.add_box(key, style! { display: flex; align-items: center; gap: 8px; padding: 2px 6px; border-radius: 4px; });
        ui.set_hover_style(item, "background: rgba(128, 128, 128, 0.12)");
        ui.focus_visible_style(item, "background: rgba(128, 128, 128, 0.16)");
        let sw = ui.add_box(
            item,
            style! { width: 10px; height: 10px; border-radius: 2px; flex-shrink: 0; },
        );
        paints[i].apply(ui, sw, "background");
        let t = ui.add_box(item, style! {});
        ui.token_style(t, &[("color", Token::Text)]);
        ui.add_text(t, name.as_str());
        let share = format!("{} · {:.0}%", value_label(*v, &st.unit), pct_of(*v));
        let s = ui.add_box(item, style! {});
        ui.token_style(s, &[("color", Token::SecondaryText)]);
        ui.add_text(s, share);
        for n in ui.children(item).to_vec() {
            hide(ui, n);
        }
        ui.set_semantics(
            item,
            Semantics::new(Role::ListItem)
                .label(format!(
                    "{name}, {}, {:.0}%",
                    value_label(*v, &st.unit),
                    pct_of(*v)
                ))
                .tab_index(if i == 0 { 0 } else { -1 }),
        );
        columns.push(item);
    }
    let tip = readout(ui, ring, 0.0);
    let inner = Inner {
        categories: names,
        series: vec![Series::new(first.name.clone(), values.clone())],
        paints,
        unit: st.unit.clone(),
        kind: st.kind,
        columns,
        place: Place::Donut {
            ring,
            slices,
            values,
            centre,
            value,
            caption,
            spans,
            radii: (r, big),
        },
        tip,
        shown: Cell::new(None),
        parts: vec![],
    };
    inner.show(ui, None);
    Chart {
        node,
        inner: Rc::new(inner),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bars(
    ui: &mut Ui,
    area: NodeId,
    h: f32,
    series: &[Series],
    paints: &[Paint],
    y: &ScaleLinear,
    band: &ScaleBand,
    st: &ChartStyle,
    slot_width: Option<f32>,
    stack: &[Vec<Option<(f32, f32)>>],
    expand: bool,
) {
    let n = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let stacked = st.kind == ChartKind::StackedBars;
    // A lollipop: a stem, and a dot at its value.
    let lolli = st.kind == ChartKind::Lollipop;
    // Side by side, each slot at most this wide; the band's leftover is air.
    let slots = if stacked { 1 } else { series.len().max(1) };
    let widest = if slots == 1 { 32.0 } else { 20.0 };
    let value = |s: usize, i: usize| series[s].values.get(i).copied().filter(|v| v.is_finite());
    let mut order = 0;
    for i in 0..n {
        let b = ui.add_box(area, style! { position: absolute; top: 0px; bottom: 0px; display: flex; justify-content: center; gap: 2px; });
        ui.update_style(b, |s| {
            s.left = Length::Percent(band.get(i) * 100.0);
            s.width = Length::Percent(band.bandwidth() * 100.0);
        });
        let mut slot_of = vec![];
        for _ in 0..slots {
            let slot = ui.add_box(
                b,
                css(&format!(
                    "position: relative; flex-grow: 1; flex-basis: 0px; max-width: {widest}px"
                )),
            );
            slot_of.push(slot);
        }
        // Each segment between its two values, as the stack has them.
        let (mut up, mut down) = (0.0f32, 0.0f32);
        let mut segments = vec![];
        for (k, _) in series.iter().enumerate() {
            let Some(v) = value(k, i) else { continue };
            let (from, to) = if !stacked {
                (0.0, v)
            } else {
                match stack[k].get(i).copied().flatten() {
                    Some(r) => r,
                    None => continue,
                }
            };
            if v >= 0.0 {
                up += v;
            } else {
                down += v;
            }
            segments.push((k, from, to));
        }
        let last_up = segments.iter().rposition(|s| s.2 > s.1);
        let last_down = segments.iter().rposition(|s| s.2 < s.1);
        for (j, &(k, from, to)) in segments.iter().enumerate() {
            let slot = slot_of[if stacked { 0 } else { k }];
            let (y0, y1) = (y.get(from).round(), y.get(to).round());
            let positive = to >= from;
            let end = Some(j) == if positive { last_up } else { last_down } || !stacked;
            // A 2px gap between stacked neighbours, in what is behind them.
            let gap_at_foot = if stacked && from != 0.0 { 1.0 } else { 0.0 };
            let gap_at_end = if stacked && !end { 1.0 } else { 0.0 };
            let len = ((y0 - y1).abs() - gap_at_foot - gap_at_end).max(1.0);
            let radius = if end { "4px" } else { "0px" };
            let corners = if positive {
                format!("{radius} {radius} 0px 0px")
            } else {
                format!("0px 0px {radius} {radius}")
            };
            let bar = if lolli {
                ui.add_box(
                    slot,
                    style! { position: absolute; left: 50%; width: 2px; margin-left: -1px; },
                )
            } else {
                ui.add_box(
                    slot,
                    css(&format!(
                        "position: absolute; left: 0px; right: 0px; border-radius: {corners}"
                    )),
                )
            };
            paints[k].apply(ui, bar, "background");
            if lolli {
                let d = ui.add_box(slot, style! { position: absolute; left: 50%; width: 8px; height: 8px; margin-left: -6px; border-radius: 6px; border-width: 2px; });
                ui.token_style(d, &[("border-color", st.surface)]);
                paints[k].apply(ui, d, "background");
                ui.update_style(d, |s| {
                    if positive {
                        s.bottom = Length::Px(h - y1 - 6.0);
                    } else {
                        s.top = Length::Px(y1 - 6.0);
                    }
                });
            }
            ui.update_style(bar, |s| {
                s.height = Length::Px(len);
                // Anchored at its foot, so it grows from there.
                if positive {
                    s.bottom = Length::Px(h - y0 + gap_at_foot);
                } else {
                    s.top = Length::Px(y0 + gap_at_foot);
                }
            });
            if st.animate && !stacked && !lolli {
                let mut grow = crate::animation::Animation::new(
                    crate::animation::Property::Height,
                    crate::animation::Value::Number(1.0),
                    crate::animation::Value::Number(len),
                    0.45,
                );
                grow.easing = threers_math::easing::Easing::CubicOut;
                grow.delay = 0.03 * order as f32;
                ui.animate(bar, grow);
            }
            order += 1;
        }
        // The value at the bar's end: one series' each, a stack's total.
        // (a grouped bar's value, only where the chart's width says it fits)
        let fits =
            |t: &str| slots == 1 || slot_width.is_some_and(|w| text_width(t, 10.0) <= w + 4.0);
        let want = match st.value_labels {
            ValueLabels::None => false,
            ValueLabels::All => true,
            ValueLabels::Auto => slots == 1 && n <= 16,
        };
        // (a whole's shares all reach 100%: nothing to say at the ends)
        if !want || expand {
            continue;
        }
        // A stack of one sign: its total at its end. Of both: each end's
        // sum, with every value labelled; else the readout says them.
        let labelled: Vec<(usize, f32)> = if stacked {
            let both = up > 0.0 && down < 0.0;
            if both && st.value_labels == ValueLabels::Auto {
                vec![]
            } else {
                [up, down]
                    .into_iter()
                    .filter(|v| *v != 0.0)
                    .map(|v| (0, v))
                    .collect()
            }
        } else {
            (0..slots)
                .filter_map(|k| value(k, i).map(|v| (k, v)))
                .collect()
        };
        for (k, v) in labelled {
            let text = value_label(v, "");
            if !fits(&text) {
                continue;
            }
            let (end_up, end_down) = (v.max(0.0), v.min(0.0));
            let l = ui.add_box(slot_of[k], style! { position: absolute; left: -24px; right: -24px; font-size: 10px; text-align: center; });
            text_box(ui, l, &text, "", Token::SecondaryText);
            ui.update_style(l, |s| {
                // (clear of a lollipop's dot)
                let clear = if lolli { 8.0 } else { 2.0 };
                if v >= 0.0 {
                    s.bottom = Length::Px(h - y.get(end_up).round() + clear);
                } else {
                    s.top = Length::Px(y.get(end_down).round() + clear);
                }
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lines(
    ui: &mut Ui,
    area: NodeId,
    w: f32,
    h: f32,
    series: &[Series],
    paints: &[Paint],
    y: &ScaleLinear,
    centres: &[f32],
    st: &ChartStyle,
    zero: f32,
) {
    let over = |w: f32, h: f32| super::over(w, h);
    for (k, s) in series.iter().enumerate() {
        // A run of values between gaps is a piece of line (d3's `defined`).
        let mut runs: Vec<Vec<(f32, f32)>> = vec![vec![]];
        for (i, v) in s.values.iter().enumerate() {
            if v.is_finite() {
                runs.last_mut().unwrap().push((centres[i] * w, y.get(*v)));
            } else if !runs.last().unwrap().is_empty() {
                runs.push(vec![]);
            }
        }
        runs.retain(|r| !r.is_empty());
        if runs.is_empty() {
            continue;
        }
        let lines: Vec<String> = runs
            .iter()
            .map(|r| super::forward(r[0], &super::pieces(r, st.curve)))
            .collect();
        // Its band, under it: high along, low back, where both are.
        if let Some((lows, highs)) = &s.band {
            let mut shapes = vec![];
            let mut run: Vec<Rung> = vec![];
            let flush = |run: &mut Vec<Rung>, shapes: &mut Vec<String>| {
                if run.len() > 1 {
                    let up: Vec<(f32, f32)> = run.iter().map(|p| p.1).collect();
                    let down: Vec<(f32, f32)> = run.iter().map(|p| p.0).collect();
                    let last = down[down.len() - 1];
                    shapes.push(format!(
                        "{} L{:.2} {:.2}{} Z",
                        super::forward(up[0], &super::pieces(&up, st.curve)),
                        last.0,
                        last.1,
                        super::backward(down[0], &super::pieces(&down, st.curve))
                    ));
                }
                run.clear();
            };
            for (i, &centre) in centres.iter().enumerate().take(s.values.len()) {
                match (
                    lows.get(i).filter(|v| v.is_finite()),
                    highs.get(i).filter(|v| v.is_finite()),
                ) {
                    (Some(l), Some(u)) => {
                        let x = centre * w;
                        run.push(((x, y.get(*l)), (x, y.get(*u))));
                    }
                    _ => flush(&mut run, &mut shapes),
                }
            }
            flush(&mut run, &mut shapes);
            if !shapes.is_empty() {
                let b = ui.add_path(area, over(w, h), shapes, [0.0, 0.0, w, h], None, true);
                paints[k].apply(ui, b, "color");
                ui.update_style(b, |st| st.opacity = 0.18);
            }
        }
        if st.area && series.len() == 1 && s.band.is_none() {
            let shapes: Vec<String> = runs
                .iter()
                .zip(&lines)
                .map(|(r, d)| {
                    let (a, b) = (r[0].0, r[r.len() - 1].0);
                    format!("{d} L{b:.2} {zero:.2} L{a:.2} {zero:.2} Z")
                })
                .collect();
            let shade = ui.add_path(area, over(w, h), shapes, [0.0, 0.0, w, h], None, true);
            paints[k].apply(ui, shade, "color");
            ui.update_style(shade, |s| s.opacity = 0.12);
        }
        let stroke = ui.add_path(area, over(w, h), lines, [0.0, 0.0, w, h], Some(2.0), false);
        paints[k].apply(ui, stroke, "color");
        // The latest value, marked.
        if series.len() == 1 {
            let (x, yy) = *runs.last().unwrap().last().unwrap();
            let dot = ui.add_box(area, css(&format!("position: absolute; width: 8px; height: 8px; border-radius: 6px; border-width: 2px; left: {}px; top: {}px", x - 6.0, yy - 6.0)));
            ui.token_style(dot, &[("border-color", st.surface)]);
            paints[k].apply(ui, dot, "background");
        }
    }
}

impl Chart {
    /// Shows each category's values, in a readout by it, while the pointer
    /// is over it or it has focus; on a line or area chart with a hairline
    /// through it and a dot on each series, on a donut by raising its slice
    /// and saying its value in the middle (the pointer finds a slice on the
    /// ring, or in the key). Tab reaches the chart once; the arrow keys,
    /// Home and End move through the categories (the points, across).
    pub fn interact<S: 'static>(&self, input: &mut Input<S>) {
        // A chart of charts: each part's category shown on all of them.
        if !self.inner.parts.is_empty() {
            let parts = self.inner.parts.clone();
            for (j, p) in parts.iter().enumerate() {
                p.interact(input);
                for (i, &c) in p.inner.columns.iter().enumerate() {
                    let all = parts.clone();
                    input.on(c, Phase::Bubble, move |_, ui, e, _| match e {
                        Event::PointerEnter | Event::Focus => show_on_all(ui, &all, Some(i), j),
                        Event::PointerLeave | Event::Blur => show_on_all(ui, &all, None, j),
                        _ => {}
                    });
                }
            }
            return;
        }
        // A group's marks show it too.
        if let Place::Groups { members, .. } = &self.inner.place {
            for (i, marks) in members.iter().enumerate() {
                for &m in marks {
                    let inner = self.inner.clone();
                    input.on(m, Phase::Bubble, move |_, ui, e, _| match e {
                        Event::PointerEnter => inner.show(ui, Some(i)),
                        Event::PointerLeave if inner.shown.get() == Some(i) => inner.show(ui, None),
                        _ => {}
                    });
                }
            }
        }
        let columns = self.inner.columns.clone();
        for (i, &c) in columns.iter().enumerate() {
            let inner = self.inner.clone();
            let columns = columns.clone();
            input.on(c, Phase::Bubble, move |_, ui, e, cx| match e {
                Event::PointerEnter | Event::Focus => inner.show(ui, Some(i)),
                Event::PointerLeave | Event::Blur => {
                    if inner.shown.get() == Some(i) {
                        inner.show(ui, None)
                    }
                }
                Event::Key { key, .. } => {
                    let last = columns.len() - 1;
                    let to = match key.as_str() {
                        "ArrowRight" | "ArrowDown" => Some((i + 1).min(last)),
                        "ArrowLeft" | "ArrowUp" => Some(i.saturating_sub(1)),
                        "Home" => Some(0),
                        "End" => Some(last),
                        _ => None,
                    };
                    if let Some(to) = to {
                        cx.focus(columns[to]);
                        cx.stop_propagation();
                        cx.prevent_default();
                    }
                }
                _ => {}
            });
        }
        // A radar's axis under the pointer: the nearest by angle.
        if let Place::Radial { ring, .. } = &self.inner.place {
            let (ring, inner) = (*ring, self.inner.clone());
            input.on(ring, Phase::Bubble, move |_, ui, e, _| match *e {
                Event::PointerMove { x, y } => {
                    let at = inner.axis_at(ui, x, y);
                    if at != inner.shown.get() {
                        inner.show(ui, at);
                    }
                }
                Event::PointerLeave => inner.show(ui, None),
                _ => {}
            });
        }
        // A donut's slice under the pointer: by its angle, on the ring.
        if let Place::Donut { ring, .. } = &self.inner.place {
            let (ring, inner) = (*ring, self.inner.clone());
            input.on(ring, Phase::Bubble, move |_, ui, e, _| match *e {
                Event::PointerMove { x, y } => {
                    let at = inner.slice_at(ui, x, y);
                    if at != inner.shown.get() {
                        inner.show(ui, at);
                    }
                }
                Event::PointerLeave => inner.show(ui, None),
                _ => {}
            });
        }
    }

    /// Shows category `index`'s readout (and crosshair), or none: what
    /// [`interact`](Self::interact) does on hover and focus.
    pub fn show(&self, ui: &mut Ui, index: Option<usize>) {
        if self.inner.parts.is_empty() {
            self.inner.show(ui, index);
        } else {
            self.inner.shown.set(index);
            show_on_all(ui, &self.inner.parts, index, 0);
        }
    }

    /// The charts a chart of charts ([`ChartKind::SmallMultiples`]) is made
    /// of, each with its own readout.
    pub fn parts(&self) -> &[Chart] {
        &self.inner.parts
    }

    /// The category whose readout shows.
    pub fn shown(&self) -> Option<usize> {
        self.inner.shown.get()
    }

    /// The readout's node: shown or not, its text the values. A donut's is
    /// the middle of its ring.
    pub fn readout(&self) -> NodeId {
        match &self.inner.place {
            Place::Donut { centre, .. } => *centre,
            _ => self.inner.tip,
        }
    }

    /// The target over category `index` (point, slice): the pointer goes
    /// there, focus stops there.
    pub fn column(&self, index: usize) -> Option<NodeId> {
        self.inner.columns.get(index).copied()
    }
}

/// Category `index` on every chart of `parts`, the hairline and dots on
/// all and the readout on the one at `with` only: one readout, not a crowd.
fn show_on_all(ui: &mut Ui, parts: &[Chart], index: Option<usize>, with: usize) {
    for (j, p) in parts.iter().enumerate() {
        p.show(ui, index);
        if j != with {
            ui.update_style(p.inner.tip, |s| s.display = Display::None);
        }
    }
}

impl Inner {
    /// The slice of a donut under `(x, y)`, if any.
    fn slice_at(&self, ui: &Ui, x: f32, y: f32) -> Option<usize> {
        let Place::Donut {
            ring, spans, radii, ..
        } = &self.place
        else {
            return None;
        };
        // (about the ring's middle: a pie's box runs on under it)
        let r = ui.rect(*ring);
        let (dx, dy) = (x - (r.x + radii.1), y - (r.y + radii.1));
        let d = dx.hypot(dy);
        if d < radii.0 || d > radii.1 {
            return None;
        }
        // Clockwise from the top, as the slices go.
        let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        spans.iter().position(|&(a0, a1)| a >= a0 && a < a1)
    }

    /// The radar's axis nearest `(x, y)` by angle, within its ring.
    fn axis_at(&self, ui: &Ui, x: f32, y: f32) -> Option<usize> {
        let Place::Radial {
            ring, size, radius, ..
        } = &self.place
        else {
            return None;
        };
        let r = ui.rect(*ring);
        let (dx, dy) = (x - (r.x + size / 2.0), y - (r.y + size / 2.0));
        let n = self.categories.len();
        if n == 0 || dx.hypot(dy) > radius * 1.15 {
            return None;
        }
        let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        Some(((a * n as f32).round() as usize) % n)
    }

    fn show(&self, ui: &mut Ui, index: Option<usize>) {
        self.shown.set(index);
        let index = index.filter(|&i| i < self.columns.len());
        if let Place::Donut {
            slices,
            values,
            value,
            caption,
            ..
        } = &self.place
        {
            let total: f32 = values.iter().sum();
            for (k, &s) in slices.iter().enumerate() {
                let o = if index.is_none_or(|i| i == k) {
                    1.0
                } else {
                    0.3
                };
                ui.update_style(s, |st| st.opacity = o);
            }
            let (big, small) = match index {
                Some(i) => {
                    let share = if total > 0.0 {
                        values[i] / total * 100.0
                    } else {
                        0.0
                    };
                    (
                        value_label(values[i], &self.unit),
                        format!("{} · {share:.0}%", self.categories[i]),
                    )
                }
                None => (
                    value_label(total, &self.unit),
                    crate::i18n::word(crate::i18n::Word::ChartTotal),
                ),
            };
            for (n, t) in [(*value, big), (*caption, small)] {
                ui.clear_children(n);
                ui.add_text(n, t);
            }
            return;
        }
        if let Place::Groups { members, .. } = &self.place {
            for (k, marks) in members.iter().enumerate() {
                let o = if index.is_none_or(|i| i == k) {
                    1.0
                } else {
                    0.25
                };
                for &m in marks {
                    ui.update_style(m, |s| s.opacity = o);
                }
            }
        }
        let tip = self.tip;
        let Some(i) = index else {
            ui.update_style(tip, |s| s.display = Display::None);
            let hidden: Vec<NodeId> = match &self.place {
                Place::Across {
                    crosshair, dots, ..
                } => crosshair.iter().chain(dots).copied().collect(),
                Place::Radial { dots, .. } => dots.clone(),
                _ => vec![],
            };
            for n in hidden {
                ui.update_style(n, |s| s.display = Display::None);
            }
            return;
        };
        ui.clear_children(tip);
        match &self.place {
            Place::Points { at } => {
                // The point's name (its category, or its series), and where
                // it is: across, then up.
                let (k, j, _, _) = at[i];
                let head = self
                    .categories
                    .get(j)
                    .filter(|c| !c.is_empty())
                    .cloned()
                    .or_else(|| (self.series.len() > 1).then(|| self.series[k].name.clone()));
                if let Some(head) = head {
                    let b = ui.add_box(tip, style! { font-size: 10px; });
                    ui.token_style(b, &[("color", Token::SecondaryText)]);
                    ui.add_text(b, head);
                }
                let row = ui.add_box(
                    tip,
                    style! { display: flex; align-items: center; gap: 6px; },
                );
                if self.series.len() > 1 {
                    let key =
                        ui.add_box(row, style! { width: 8px; height: 8px; border-radius: 4px; });
                    self.paints[k].apply(ui, key, "background");
                }
                let x = self.series[k]
                    .x
                    .as_ref()
                    .and_then(|x| x.get(j).copied())
                    .unwrap_or(0.0);
                let v = self.series[k].values.get(j).copied().unwrap_or(0.0);
                let val = ui.add_box(row, style! { font-weight: 600; });
                ui.add_text(
                    val,
                    format!("{}, {}", value_label(x, ""), value_label(v, &self.unit)),
                );
                if let Some(size) = self.series[k].sizes.as_ref().and_then(|s| s.get(j)) {
                    let b = ui.add_box(row, style! {});
                    ui.token_style(b, &[("color", Token::SecondaryText)]);
                    ui.add_text(b, format!("· {}", value_label(*size, "")));
                }
            }
            Place::At { notes, .. } | Place::Groups { notes, .. } => {
                let note = &notes[i];
                if !note.head.is_empty() {
                    let b = ui.add_box(tip, style! { font-size: 10px; });
                    ui.token_style(b, &[("color", Token::SecondaryText)]);
                    ui.add_text(b, note.head.as_str());
                }
                for (key, value, what) in &note.rows {
                    let row = ui.add_box(
                        tip,
                        style! { display: flex; align-items: center; gap: 6px; },
                    );
                    if let Some(p) = key {
                        let k = ui.add_box(
                            row,
                            style! { width: 10px; height: 2px; border-radius: 1px; },
                        );
                        p.apply(ui, k, "background");
                    }
                    let v = ui.add_box(row, style! { font-weight: 600; });
                    ui.add_text(v, value.as_str());
                    if !what.is_empty() {
                        let w = ui.add_box(row, style! {});
                        ui.token_style(w, &[("color", Token::SecondaryText)]);
                        ui.add_text(w, what.as_str());
                    }
                }
            }
            _ => self.category_rows(ui, i),
        }
        // Beside its mark, on whichever side has more room.
        let side = |s: &mut crate::Style, at: f32, room: f32| {
            if at <= 0.6 {
                s.left = Length::PercentPlus(at * 100.0, room);
                s.right = Length::Auto;
            } else {
                s.right = Length::PercentPlus((1.0 - at) * 100.0, room);
                s.left = Length::Auto;
            }
        };
        match &self.place {
            Place::Across {
                centres,
                half,
                area_width,
                crosshair,
                dots,
                dots_y,
            } => {
                let c = centres[i];
                ui.update_style(tip, |s| {
                    s.display = Display::Flex;
                    // (past the band: from its far side)
                    if c <= 0.5 {
                        s.left = Length::PercentPlus((c + half) * 100.0, 8.0);
                        s.right = Length::Auto;
                    } else {
                        s.right = Length::PercentPlus((1.0 - c + half) * 100.0, 8.0);
                        s.left = Length::Auto;
                    }
                });
                if let (Some(ch), Some(w)) = (crosshair, area_width) {
                    let x = c * w;
                    ui.update_style(*ch, |s| {
                        s.display = Display::Block;
                        s.left = Length::Px(x.round());
                    });
                    for (k, &d) in dots.iter().enumerate() {
                        let y = dots_y[k].get(i).copied().flatten();
                        ui.update_style(d, |s| match y {
                            Some(y) => {
                                s.display = Display::Block;
                                s.left = Length::Px(x - 6.0);
                                s.top = Length::Px(y - 6.0);
                            }
                            None => s.display = Display::None,
                        });
                    }
                }
            }
            Place::Rows { mid, ends } => {
                let (m, e) = (mid[i], ends[i]);
                ui.update_style(tip, |s| {
                    s.display = Display::Flex;
                    s.top = Length::Px(m - 12.0);
                    side(s, e, 10.0);
                });
            }
            Place::Points { at } => {
                let (_, _, x, y) = at[i];
                ui.update_style(tip, |s| {
                    s.display = Display::Flex;
                    s.top = Length::Px(y - 12.0);
                    side(s, x, 14.0);
                });
            }
            Place::At { at, .. } | Place::Groups { at, .. } => {
                let (l, r, top) = at[i];
                ui.update_style(tip, |s| {
                    s.display = Display::Flex;
                    s.top = Length::Px(top);
                    // (past the mark's far side)
                    if (l + r) / 2.0 <= 0.6 {
                        s.left = Length::PercentPlus(r * 100.0, 8.0);
                        s.right = Length::Auto;
                    } else {
                        s.right = Length::PercentPlus((1.0 - l) * 100.0, 8.0);
                        s.left = Length::Auto;
                    }
                });
            }
            Place::Radial { size, dots, at, .. } => {
                ui.update_style(tip, |s| {
                    s.display = Display::Flex;
                    s.top = Length::Px(0.0);
                    s.left = Length::Px(size + 8.0);
                    s.right = Length::Auto;
                });
                for (k, &d) in dots.iter().enumerate() {
                    let p = at[k].get(i).copied().flatten();
                    ui.update_style(d, |s| match p {
                        Some((x, y)) => {
                            s.display = Display::Block;
                            s.left = Length::Px(x - 6.0);
                            s.top = Length::Px(y - 6.0);
                        }
                        None => s.display = Display::None,
                    });
                }
            }
            Place::Donut { .. } => {}
        }
    }

    /// A category's readout: its name, then a row per series, the value
    /// first, keyed by a stroke of its colour; a stack's total under them.
    fn category_rows(&self, ui: &mut Ui, i: usize) {
        let tip = self.tip;
        if !self.categories[i].is_empty() {
            let head = ui.add_box(tip, style! { font-size: 10px; });
            ui.token_style(head, &[("color", Token::SecondaryText)]);
            ui.add_text(head, self.categories[i].as_str());
        }
        let stacked = matches!(
            self.kind,
            ChartKind::StackedBars | ChartKind::StackedArea | ChartKind::Streamgraph
        );
        let mut rows: Vec<usize> = (0..self.series.len()).collect();
        if stacked {
            // (top to bottom, as the stack shows them)
            rows.reverse();
        }
        let mut total = 0.0;
        for k in rows {
            let v = value_of(&self.series, k, i);
            total += v.unwrap_or(0.0);
            let row = ui.add_box(
                tip,
                style! { display: flex; align-items: center; gap: 6px; },
            );
            if self.series.len() > 1 {
                let key = ui.add_box(
                    row,
                    style! { width: 10px; height: 2px; border-radius: 1px; },
                );
                self.paints[k].apply(ui, key, "background");
            }
            let shown = v.map_or("–".to_string(), |v| value_label(v, &self.unit));
            let val = ui.add_box(row, style! { font-weight: 600; });
            ui.add_text(val, shown);
            if self.series.len() > 1 {
                let name = ui.add_box(row, style! {});
                ui.token_style(name, &[("color", Token::SecondaryText)]);
                ui.add_text(name, self.series[k].name.as_str());
            }
            // Its band there, low to high.
            if let Some((l, u)) = &self.series[k].band
                && let (Some(l), Some(u)) = (finite_at(l, i), finite_at(u, i))
            {
                let b = ui.add_box(row, style! {});
                ui.token_style(b, &[("color", Token::SecondaryText)]);
                ui.add_text(
                    b,
                    format!("{} – {}", value_label(l, ""), value_label(u, &self.unit)),
                );
            }
        }
        if stacked && self.series.len() > 1 {
            let row = ui.add_box(tip, style! { display: flex; gap: 6px; padding-top: 2px; });
            let val = ui.add_box(row, style! { font-weight: 600; });
            ui.add_text(val, value_label(total, &self.unit));
            let name = ui.add_box(row, style! {});
            ui.token_style(name, &[("color", Token::SecondaryText)]);
            ui.add_text(name, crate::i18n::word(crate::i18n::Word::ChartTotal));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Input;
    use crate::text_field::KeyModifiers;
    use crate::{FixedWidthText, NodeKind};

    fn under(ui: &Ui, n: NodeId, out: &mut Vec<NodeId>) {
        for &c in ui.children(n) {
            out.push(c);
            under(ui, c, out);
        }
    }

    fn all(ui: &Ui, n: NodeId) -> Vec<NodeId> {
        let mut v = vec![];
        under(ui, n, &mut v);
        v
    }

    fn text(ui: &Ui, n: NodeId) -> String {
        all(ui, n)
            .into_iter()
            .filter_map(|c| match ui.kind(c) {
                NodeKind::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The bars: what has rounded corners at one end only.
    fn bars(ui: &Ui, n: NodeId) -> Vec<NodeId> {
        all(ui, n)
            .into_iter()
            .filter(|&c| {
                ui.style(c)
                    .corner_radii
                    .is_some_and(|r| r.contains(&Length::Px(0.0)) && r.contains(&Length::Px(4.0)))
            })
            .collect()
    }

    #[test]
    fn numbers_read_as_an_axis_and_a_label_say_them() {
        assert_eq!(tick_label(1500.0, 1, 1), "1.5K");
        assert_eq!(tick_label(-20.0, 0, 0), "−20");
        assert_eq!(
            tick_label(-0.001, 1, 0),
            "0.0",
            "no sign on what rounds to 0"
        );
        assert_eq!(tick_label(2_000_000.0, 0, 2), "2M");
        assert_eq!(value_label(12_900.0, ""), "12.9K");
        assert_eq!(value_label(8_800.0, ""), "8800");
        assert_eq!(value_label(-3.25, ""), "−3.25");
        assert_eq!(value_label(4.0, "%"), "4%");
        assert_eq!(value_label(2.10, "M"), "2.1M");
    }

    #[test]
    fn bars_stand_on_zero_at_their_values() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            width: Some(300.0),
            height: 116.0,
            animate: false,
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Steps",
            &["Mon", "Tue"],
            &[Series::new("Steps", [4.0, 8.0])],
            &st,
        );
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        // 80 pixels from 0 to 8 (ticks at 0, 2 … 8).
        let b = bars(&ui, c.node);
        let h: Vec<f32> = b.iter().map(|&n| ui.rect(n).height).collect();
        assert_eq!(h, [40.0, 80.0]);
        let feet: Vec<f32> = b
            .iter()
            .map(|&n| ui.rect(n).y + ui.rect(n).height)
            .collect();
        assert_eq!(feet[0], feet[1], "one baseline");
        // At most 32 pixels wide, whatever the band.
        assert!(b.iter().all(|&n| ui.rect(n).width <= 32.0));
        // The axis's values, the categories, each bar's value.
        let t = text(&ui, c.node);
        for want in ["0", "2", "4", "6", "8", "Mon", "Tue"] {
            assert!(t.split(' ').any(|w| w == want), "{want} in {t}");
        }
    }

    #[test]
    fn a_stack_goes_up_for_gains_and_down_for_losses() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::StackedBars,
            width: Some(300.0),
            ..Default::default()
        };
        let series = [
            Series::new("Sales", [40.0]),
            Series::new("Services", [10.0]),
            Series::new("Costs", [-30.0]),
        ];
        let c = chart(&mut ui, root, "Cash", &["Jan"], &series, &st);
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        let b: Vec<_> = bars(&ui, c.node).iter().map(|&n| ui.rect(n)).collect();
        // Only the ends of the stack are rounded: services on top, costs below.
        assert_eq!(b.len(), 2);
        let (services, costs) = (b[0], b[1]);
        assert!(
            costs.y > services.y + services.height,
            "{services:?} {costs:?}"
        );
        // Gains and losses in the readout, and their net.
        c.show(&mut ui, Some(0));
        let t = text(&ui, c.readout());
        assert!(
            t.contains("40 Sales") && t.contains("−30 Costs") && t.contains("20 Total"),
            "{t}"
        );
    }

    #[test]
    fn a_gap_in_the_values_breaks_the_line() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Lines,
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Rain",
            &[],
            &[Series::new("Rain", [1.0, 2.0, f32::NAN, 3.0, 2.0])],
            &st,
        );
        let strokes: Vec<_> = all(&ui, c.node)
            .into_iter()
            .filter_map(|n| match ui.kind(n) {
                NodeKind::Path { d, fill: false, .. } => Some(d.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].len(), 2, "two pieces: {:?}", strokes[0]);
    }

    #[test]
    fn hover_and_arrow_keys_show_each_category() {
        let mut ui = Ui::new();
        let mut input: Input<()> = Input::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Lines,
            width: Some(300.0),
            unit: "°".into(),
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Temperature",
            &["Mon", "Tue", "Wed"],
            &[
                Series::new("High", [20.0, 24.0, 22.0]),
                Series::new("Low", [11.0, 13.0, 12.5]),
            ],
            &st,
        );
        c.interact(&mut input);
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        assert_eq!(c.shown(), None);
        let r = ui.rect(c.column(1).unwrap());
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + r.width / 2.0,
                y: r.y + 40.0,
            },
        );
        assert_eq!(c.shown(), Some(1));
        assert_eq!(text(&ui, c.readout()), "Tue 24° High 13° Low");
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        assert!(ui.rect(c.readout()).width > 0.0, "shown");
        // Away: gone.
        input.dispatch(&mut ui, &mut (), Event::PointerMove { x: 399.0, y: 299.0 });
        assert_eq!(c.shown(), None);
        // Tab stops at the first; arrows go on, End to the last.
        let key = |k: &str| Event::Key {
            key: k.into(),
            modifiers: KeyModifiers::default(),
        };
        input.set_focus(&mut ui, &mut (), c.column(0));
        assert_eq!(c.shown(), Some(0));
        input.dispatch(&mut ui, &mut (), key("ArrowRight"));
        assert_eq!((c.shown(), input.focused()), (Some(1), c.column(1)));
        input.dispatch(&mut ui, &mut (), key("End"));
        assert_eq!(c.shown(), Some(2));
        assert_eq!(text(&ui, c.readout()), "Wed 22° High 12.5° Low");
        let items: Vec<_> = ui
            .accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::ListItem)
            .map(|a| a.name)
            .collect();
        assert_eq!(items[1], "Tue: High 24°, Low 13°");
    }

    #[test]
    fn a_donut_folds_the_smallest_and_finds_slices_by_angle() {
        let mut ui = Ui::new();
        let mut input: Input<()> = Input::new();
        let root = ui.root();
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let values = [50.0, 1.0, 40.0, 30.0, 20.0, 2.0, 10.0, 15.0, 3.0, 29.0];
        let st = ChartStyle {
            kind: ChartKind::Donut,
            height: 100.0,
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Parts",
            &names,
            &[Series::new("Parts", values)],
            &st,
        );
        c.interact(&mut input);
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        // Seven largest in their order, then the rest: 1 + 2 + 3.
        let items: Vec<_> = ui
            .accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::ListItem)
            .map(|a| a.name)
            .collect();
        assert_eq!(items.len(), 8);
        assert_eq!(items[0], "a, 50, 25%");
        assert_eq!(items[7], "Other, 6, 3%");
        assert_eq!(text(&ui, c.readout()), "200 Total");
        // Just right of the top, on the ring: the first slice.
        let r = ui.rect(ui.children(c.node)[0]);
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 55.0,
                y: r.y + 5.0,
            },
        );
        assert_eq!(c.shown(), Some(0));
        assert_eq!(text(&ui, c.readout()), "50 a · 25%");
        // Its hole is nothing.
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 50.0,
                y: r.y + 50.0,
            },
        );
        assert_eq!(c.shown(), None);
        // Just left of the top: the last.
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 45.0,
                y: r.y + 5.0,
            },
        );
        assert_eq!(c.shown(), Some(7));
    }

    #[test]
    fn bars_across_end_at_their_values() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::HorizontalBars,
            width: Some(300.0),
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Langs",
            &["Rust", "Go"],
            &[Series::new("Share", [40.0, 20.0])],
            &st,
        );
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        let b = bars(&ui, c.node);
        let w: Vec<f32> = b.iter().map(|&n| ui.rect(n).width).collect();
        assert!((w[0] - 2.0 * w[1]).abs() < 0.5, "{w:?}");
        assert_eq!(ui.rect(b[0]).x, ui.rect(b[1]).x, "from one baseline");
        assert!(ui.rect(b[0]).y < ui.rect(b[1]).y, "in order, down");
    }

    #[test]
    fn areas_stack_and_scatter_points_are_targets() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::StackedArea,
            ..Default::default()
        };
        let a = chart(
            &mut ui,
            root,
            "Mix",
            &["2024", "2025"],
            &[
                Series::new("Gas", [3.0, 2.0]),
                Series::new("Wind", [1.0, f32::NAN]),
            ],
            &st,
        );
        a.show(&mut ui, Some(0));
        assert_eq!(text(&ui, a.readout()), "2024 1 Wind 3 Gas 4 Total");
        a.show(&mut ui, Some(1));
        assert_eq!(text(&ui, a.readout()), "2025 – Wind 2 Gas 2 Total");
        let st = ChartStyle {
            kind: ChartKind::Scatter,
            ..Default::default()
        };
        let s = chart(
            &mut ui,
            root,
            "Fit",
            &[],
            &[
                Series::points("A", &[(3.0, 1.0), (1.0, 2.0)]),
                Series::points("B", &[(2.0, 5.0)]),
            ],
            &st,
        );
        ui.layout(400.0, 600.0, &mut FixedWidthText(7.0));
        // A target each, in order across.
        let xs: Vec<f32> = (0..3).map(|i| ui.rect(s.column(i).unwrap()).x).collect();
        assert!(xs[0] < xs[1] && xs[1] < xs[2], "{xs:?}");
        s.show(&mut ui, Some(1));
        assert_eq!(text(&ui, s.readout()), "B 2, 5");
    }

    #[test]
    fn box_stats_match_d3s_quantiles() {
        // d3.quantile([1, 2, 3, 4, 5, 6, 7, 8, 9, 100], p): 3.25, 5.5, 7.75.
        let b = more::stats(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 100.0]).unwrap();
        assert_eq!((b.q1, b.median, b.q3), (3.25, 5.5, 7.75));
        // 100 is past 1.5 boxes over the third quartile: an outlier.
        assert_eq!((b.low, b.high), (1.0, 9.0));
        assert!(more::stats(&[f32::NAN]).is_none());
    }

    #[test]
    fn histograms_bin_and_waterfalls_run() {
        let mut ui = Ui::new();
        let root = ui.root();
        let values: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let st = ChartStyle {
            kind: ChartKind::Histogram,
            ..Default::default()
        };
        let h = chart(
            &mut ui,
            root,
            "Spread",
            &[],
            &[Series::new("v", values)],
            &st,
        );
        // Sturges: 5 bins over 0 to 15, rounded to steps of 2 from 0 to 16.
        let items: Vec<_> = ui
            .accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::ListItem)
            .map(|a| a.name)
            .collect();
        assert_eq!(items.len(), 8, "{items:?}");
        assert_eq!(items[0], "0 – 2, 2");
        assert_eq!(items[7], "14 – 16, 2", "the last edge inclusive");
        h.show(&mut ui, Some(0));
        assert_eq!(text(&ui, h.readout()), "0 – 2 2");
        let st = ChartStyle {
            kind: ChartKind::Waterfall,
            ..Default::default()
        };
        let w = chart(
            &mut ui,
            root,
            "Bridge",
            &["In", "Out"],
            &[Series::new("Δ", [10.0, -4.0])],
            &st,
        );
        w.show(&mut ui, Some(1));
        assert_eq!(text(&ui, w.readout()), "Out −4 6 Total");
        w.show(&mut ui, Some(2));
        assert_eq!(text(&ui, w.readout()), "Total 6");
    }

    #[test]
    fn a_heatmap_colours_by_value_and_crosses_zero_from_grey() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Heatmap,
            width: Some(300.0),
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Change",
            &["a", "b", "c"],
            &[Series::new("x", [-5.0, 0.0, 5.0])],
            &st,
        );
        let fills: Vec<Rgba> = (0..3)
            .map(|i| ui.style(c.column(i).unwrap()).background.unwrap())
            .collect();
        // Red below, grey at zero, blue above.
        assert!(
            fills[0][0] > fills[0][2] && fills[2][2] > fills[2][0],
            "{fills:?}"
        );
        assert!((fills[1][0] - fills[1][2]).abs() < 0.05, "{:?}", fills[1]);
        c.show(&mut ui, Some(2));
        assert_eq!(text(&ui, c.readout()), "c 5");
    }

    #[test]
    fn stacks_take_d3s_offsets() {
        let series = [Series::new("a", [1.0, 3.0]), Series::new("b", [3.0, 1.0])];
        // Expand: each category's parts as shares, to 1.
        let e = stack_of(&series, 2, StackOffset::Expand);
        assert_eq!((e[0][0], e[1][0]), (Some((0.0, 0.25)), Some((0.25, 1.0))));
        // Silhouette: centred on zero.
        let s = stack_of(&series, 2, StackOffset::Silhouette);
        assert_eq!((s[0][1], s[1][1]), (Some((-2.0, 1.0)), Some((1.0, 2.0))));
        // Wiggle: the first category from zero; here the layers swap sizes
        // and the middle moves against the change (d3 gives 0, then -1).
        let w = stack_of(&series, 2, StackOffset::Wiggle);
        assert_eq!(w[0][0], Some((0.0, 1.0)));
        assert_eq!(w[0][1], Some((-1.0, 2.0)));
    }

    #[test]
    fn step_curves_hold_until_halfway_and_areas_close_backwards() {
        use super::super::{backward, forward, pieces, Curve};
        let pts = [(0.0, 10.0), (10.0, 20.0)];
        assert_eq!(
            forward(pts[0], &pieces(&pts, Curve::Step)),
            "M0.00 10.00 L5.00 10.00 L5.00 20.00 L10.00 20.00"
        );
        // Back along a smooth one: the same cubics, their ends swapped.
        let smooth = [(0.0, 0.0), (10.0, 5.0), (20.0, 0.0)];
        let p = pieces(&smooth, Curve::Smooth);
        let back = backward(smooth[0], &p);
        assert!(
            back.starts_with(" C") && back.ends_with("0.00 0.00"),
            "{back}"
        );
        assert_eq!(back.matches('C').count(), 2);
    }

    #[test]
    fn treemaps_tile_and_dumbbells_say_the_gap() {
        let mut ui = Ui::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Treemap,
            width: Some(200.0),
            height: 100.0,
            ..Default::default()
        };
        let t = chart(
            &mut ui,
            root,
            "Disk",
            &["a", "b", "c"],
            &[Series::new("GB", [3.0, 1.0, 0.0])],
            &st,
        );
        ui.layout(400.0, 400.0, &mut FixedWidthText(7.0));
        let area = |i: usize| {
            let r = ui.rect(t.column(i).unwrap());
            (r.width + 2.0) * (r.height + 2.0)
        };
        // Three to one, and nothing is no tile.
        assert!(
            (area(0) / area(1) - 3.0).abs() < 0.05,
            "{} {}",
            area(0),
            area(1)
        );
        assert!(t.column(2).is_none());
        t.show(&mut ui, Some(1));
        assert_eq!(text(&ui, t.readout()), "b 1 25%");
        let st = ChartStyle {
            kind: ChartKind::Dumbbell,
            ..Default::default()
        };
        let d = chart(
            &mut ui,
            root,
            "Life",
            &["Japan"],
            &[Series::new("1990", [78.8]), Series::new("2020", [84.6])],
            &st,
        );
        d.show(&mut ui, Some(0));
        assert_eq!(text(&ui, d.readout()), "Japan 78.8 1990 84.6 2020 +5.8");
    }

    #[test]
    fn a_pie_finds_slices_to_its_middle() {
        let mut ui = Ui::new();
        let mut input: Input<()> = Input::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Donut,
            hole: 0.0,
            height: 100.0,
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Share",
            &["a", "b"],
            &[Series::new("v", [1.0, 1.0])],
            &st,
        );
        c.interact(&mut input);
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        let r = ui.rect(ui.children(c.node)[0]);
        // Right of the middle, near it: the first half.
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 52.0,
                y: r.y + 50.0,
            },
        );
        assert_eq!(c.shown(), Some(0));
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 48.0,
                y: r.y + 50.0,
            },
        );
        assert_eq!(c.shown(), Some(1));
    }

    #[test]
    fn funnels_bullets_and_spans_say_what_they_show() {
        let mut ui = Ui::new();
        let root = ui.root();
        let kind = |kind| ChartStyle {
            kind,
            ..Default::default()
        };
        let f = chart(
            &mut ui,
            root,
            "Funnel",
            &["Visit", "Cart", "Paid"],
            &[Series::new("n", [1000.0, 400.0, 100.0])],
            &kind(ChartKind::Funnel),
        );
        f.show(&mut ui, Some(2));
        assert_eq!(
            text(&ui, f.readout()),
            "Paid 100 25% Cart → Paid 10% Visit → Paid"
        );
        let b = chart(
            &mut ui,
            root,
            "Targets",
            &["Profit"],
            &[Series::new("Actual", [68.0]), Series::new("Target", [80.0])],
            &kind(ChartKind::Bullet),
        );
        b.show(&mut ui, Some(0));
        assert_eq!(text(&ui, b.readout()), "Profit 68 Actual 80 Target −12");
        let g = chart(
            &mut ui,
            root,
            "Plan",
            &["Build"],
            &[Series::spans("Plan", &[(2.0, 8.0)])],
            &kind(ChartKind::RangeBars),
        );
        g.show(&mut ui, Some(0));
        assert_eq!(text(&ui, g.readout()), "Build 2 – 8 6 Δ");
        let l = chart(
            &mut ui,
            root,
            "Forecast",
            &["J", "F"],
            &[Series::new("Mid", [10.0, 12.0]).with_band([8.0, 9.0], [12.0, 15.0])],
            &ChartStyle {
                kind: ChartKind::Lines,
                width: Some(300.0),
                ..Default::default()
            },
        );
        l.show(&mut ui, Some(1));
        assert_eq!(text(&ui, l.readout()), "F 12 9 – 15");
    }

    #[test]
    fn a_radar_finds_the_axis_nearest_the_pointer() {
        let mut ui = Ui::new();
        let mut input: Input<()> = Input::new();
        let root = ui.root();
        let st = ChartStyle {
            kind: ChartKind::Radar,
            height: 200.0,
            ..Default::default()
        };
        let c = chart(
            &mut ui,
            root,
            "Phones",
            &["Battery", "Camera", "Screen", "Speed"],
            &[Series::new("A", [8.0, 9.0, 7.0, 6.0])],
            &st,
        );
        c.interact(&mut input);
        ui.layout(500.0, 400.0, &mut FixedWidthText(7.0));
        let r = ui.rect(ui.children(c.node)[0]);
        // Right of the middle: the second axis (clockwise from the top).
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 160.0,
                y: r.y + 104.0,
            },
        );
        assert_eq!(c.shown(), Some(1));
        assert_eq!(text(&ui, c.readout()), "Camera 9");
        // Below: the third.
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 98.0,
                y: r.y + 160.0,
            },
        );
        assert_eq!(c.shown(), Some(2));
    }

    #[test]
    fn waffles_count_a_hundred_and_calendars_find_weekdays() {
        assert_eq!(more::shares(&[1.0, 1.0, 1.0], 100), vec![34, 33, 33]);
        assert_eq!(
            more::shares(&[12.0, 16.0, 5.0, 4.0, 3.0], 100)
                .iter()
                .sum::<usize>(),
            100
        );
        let mut ui = Ui::new();
        let root = ui.root();
        let w = chart(
            &mut ui,
            root,
            "Time",
            &["Meet", "Code"],
            &[Series::new("h", [1.0, 3.0])],
            &ChartStyle {
                kind: ChartKind::Waffle,
                ..Default::default()
            },
        );
        w.show(&mut ui, Some(1));
        assert_eq!(text(&ui, w.readout()), "Code 75% 3");
        let st = ChartStyle {
            kind: ChartKind::Calendar,
            first_weekday: 2,
            height: 70.0,
            ..Default::default()
        };
        let days: Vec<f32> = (0..10).map(|d| d as f32).collect();
        let c = chart(&mut ui, root, "Days", &[], &[Series::new("n", days)], &st);
        ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
        // From a Wednesday: the sixth day is the next week's Monday.
        let (wed, mon) = (ui.rect(c.column(0).unwrap()), ui.rect(c.column(5).unwrap()));
        assert!(mon.x > wed.x && mon.y < wed.y, "{wed:?} {mon:?}");
    }

    #[test]
    fn slopes_say_the_change_and_multiples_share_a_scale() {
        let mut ui = Ui::new();
        let root = ui.root();
        let s = chart(
            &mut ui,
            root,
            "Share",
            &["2015", "2025"],
            &[
                Series::new("Alpha", [34.0, 22.0]),
                Series::new("Beta", [21.0, 31.0]),
            ],
            &ChartStyle {
                kind: ChartKind::Slope,
                ..Default::default()
            },
        );
        s.show(&mut ui, Some(1));
        assert_eq!(text(&ui, s.readout()), "Beta 21 2015 31 2025 +10");
        let m = chart(
            &mut ui,
            root,
            "Regions",
            &["a", "b"],
            &[
                Series::new("EU", [1.0, 2.0]),
                Series::new("US", [10.0, 20.0]),
            ],
            &ChartStyle {
                kind: ChartKind::SmallMultiples,
                ..Default::default()
            },
        );
        assert_eq!(m.parts().len(), 2);
        m.show(&mut ui, Some(1));
        // The same category on both; the readout on the first only.
        assert_eq!(
            m.parts().iter().map(|p| p.shown()).collect::<Vec<_>>(),
            [Some(1), Some(1)]
        );
        ui.layout(400.0, 600.0, &mut FixedWidthText(7.0));
        assert!(ui.rect(m.parts()[0].readout()).width > 0.0);
        assert_eq!(ui.rect(m.parts()[1].readout()).width, 0.0);
        // One scale: the EU's top gridline is the US's.
        let top_tick = |p: &Chart| {
            all(&ui, p.node)
                .into_iter()
                .filter_map(|n| match ui.kind(n) {
                    NodeKind::Text(t) => t.parse::<f32>().ok(),
                    _ => None,
                })
                .fold(0.0f32, f32::max)
        };
        assert_eq!(top_tick(&m.parts()[0]), top_tick(&m.parts()[1]));
    }

    #[test]
    fn a_rose_finds_wedges_by_angle() {
        let mut ui = Ui::new();
        let mut input: Input<()> = Input::new();
        let root = ui.root();
        let c = chart(
            &mut ui,
            root,
            "Months",
            &["Jan", "Feb", "Mar", "Apr"],
            &[Series::new("n", [4.0, 1.0, 9.0, 2.0])],
            &ChartStyle {
                kind: ChartKind::Rose,
                height: 200.0,
                ..Default::default()
            },
        );
        c.interact(&mut input);
        ui.layout(500.0, 400.0, &mut FixedWidthText(7.0));
        let r = ui.rect(ui.children(c.node)[0]);
        // Below the middle: the third wedge.
        input.dispatch(
            &mut ui,
            &mut (),
            Event::PointerMove {
                x: r.x + 100.0,
                y: r.y + 150.0,
            },
        );
        assert_eq!(c.shown(), Some(2));
        assert_eq!(text(&ui, c.readout()), "Mar 9");
    }
}
