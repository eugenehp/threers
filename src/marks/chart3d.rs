//! Charts in three dimensions, built from marks: bars standing on a floor
//! (a row going back for each series), stacked bars, a line along each
//! series' row, a scatter plot in a box of three axes, a surface over a
//! grid, and a donut's slices extruded.
//!
//! The axes are d3's: each value range rounded out to round numbers
//! ([`ScaleLinear::nice`](crate::math::ScaleLinear::nice)), gridlines at its ticks on the back and left
//! walls (and the floor, for a scatter plot), labelled to the places the
//! step needs. Categories run along the front edge, series down the right.
//! Colours are a categorical palette by series, or a [`ColorRamp`](crate::math::ColorRamp) by value.
//!
//! A [`Chart3d`](crate::marks::chart3d::Chart3d) is layers to draw over a scene ([`layers`](crate::marks::chart3d::Chart3d::layers)),
//! a floor and — for a surface — a mesh for the scene
//! ([`add_to`](crate::marks::chart3d::Chart3d::add_to)), and what a picked instance of its data
//! layer stands for ([`describe`](crate::marks::chart3d::Chart3d::describe),
//! [`highlight`](crate::marks::chart3d::Chart3d::highlight)).
//!
//! ```no_run
//! use threers::captions::CaptionFont;
//! use threers::marks::chart3d::{Chart3d, Chart3dKind, Chart3dStyle, Series3d};
//!
//! let style = Chart3dStyle { kind: Chart3dKind::Bars, ..Default::default() };
//! let mut chart = Chart3d::new(
//!     &["Q1", "Q2", "Q3", "Q4"],
//!     &[Series3d::new("North", [3.1, 3.6, 4.2, 4.8]), Series3d::new("South", [2.4, 2.2, 2.9, 3.5])],
//!     &style,
//!     CaptionFont::builtin(),
//! );
//! let mut scene = threers::Scene::new();
//! chart.add_to(&mut scene);
//! let camera = chart.camera(16.0 / 9.0);
//! // Render the scene, place the labels for the view, then draw
//! // `chart.layers()` over it.
//! # let _ = camera;
//! ```

use crate::captions::CaptionFont;
use crate::math::{tick_decimals, ColorRamp, ScaleBand, ScaleLinear, Vector3};
use crate::{
    BoxGeometry, BufferAttribute, BufferGeometry, Color, Mesh, Object3D, PerspectiveCamera,
    PlaneGeometry, Scene, StandardMaterial,
};

use super::{
    LabelAnchor, Mark, MarkView, PointMarks, PolygonFeature, PolygonMarks, SegmentMarks,
    ShapeMarks, TextLabel, TextLabels,
};

/// What a [`Chart3d`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chart3dKind {
    /// A bar per category and series: categories across, each series a row
    /// going back.
    #[default]
    Bars,
    /// Each category's series on one bar: gains up, losses down (d3's
    /// diverging stack).
    StackedBars,
    /// A line through each series' values, along its row, with a drop to
    /// the floor from each point.
    Lines,
    /// A dot per value at its series' `x` and `z`: three measures at once.
    /// With [`sizes`](Series3d::sizes), bubbles: four, each one's area its
    /// size.
    Scatter,
    /// The first series' values as changes, each bar floating from the
    /// running total to the next, gains and losses in two colours, the
    /// total last ([`Chart3dStyle::total`]).
    Waterfall,
    /// The first series' values counted into bins between round numbers
    /// (d3's `bin`, Sturges' count), the bars touching.
    Histogram,
    /// A stem up from the floor and a dot at its value for each category
    /// and series, in [`Bars`](Self::Bars)' rows: less ink.
    Lollipop,
    /// The first series' values as stages stacked down from the top, each
    /// a disc as wide as its value: how many go on from each to the next.
    Funnel,
    /// Each category a wedge of one angle, its area its value, the series
    /// stacked outward, extruded: Nightingale's rose.
    Rose,
    /// The first series' values a day each, as columns: a row per weekday
    /// ([`Chart3dStyle::weekdays`], from [`first_weekday`](Chart3dStyle::first_weekday)),
    /// a week each across, coloured by value.
    Calendar,
    /// The first series' values as tiles on the floor whose areas they are
    /// (d3's `treemapSquarify`), each raised as high as its value and
    /// coloured by it.
    Treemap,
    /// The series as rows of a grid of heights, a surface over it coloured
    /// by value.
    Surface,
    /// The first series' values as slices of a ring, extruded; clockwise
    /// from the back seen from above, in their order. Past eight, the
    /// smallest are one slice, [`Chart3dStyle::other`].
    Donut,
    /// The first series' [`samples`](Series3d::samples) a density curve per
    /// category (a Gaussian kernel, Silverman's bandwidth), each standing
    /// in its own row going back, the value along the front: a joyplot.
    Ridgeline,
    /// Each series' [`ohlc`](Series3d::ohlc) as candles along its row going
    /// back: a body from open to close, rising and falling in two colours,
    /// a wick from low to high.
    Candlestick,
}

/// One series of a [`Chart3d`]: a value per category (`NAN` for none).
#[derive(Debug, Clone, PartialEq)]
pub struct Series3d {
    pub name: String,
    pub values: Vec<f32>,
    /// Where each value is across, for [`Chart3dKind::Scatter`].
    pub x: Option<Vec<f32>>,
    /// Where each value is going back, for [`Chart3dKind::Scatter`].
    pub z: Option<Vec<f32>>,
    /// Each value's size, on a [`Chart3dKind::Scatter`]: bubbles.
    pub sizes: Option<Vec<f32>>,
    /// Its own colour; else the palette's next.
    pub color: Option<[u8; 4]>,
    /// Each category's values, for a [`Chart3dKind::Ridgeline`].
    pub samples: Option<Vec<Vec<f32>>>,
    /// Each category's open, high, low and close, for a
    /// [`Chart3dKind::Candlestick`].
    pub ohlc: Option<Vec<[f32; 4]>>,
}

impl Series3d {
    pub fn new(name: impl Into<String>, values: impl Into<Vec<f32>>) -> Self {
        Self {
            name: name.into(),
            values: values.into(),
            x: None,
            z: None,
            sizes: None,
            color: None,
            samples: None,
            ohlc: None,
        }
    }

    /// Each category's values, for a [`Chart3dKind::Ridgeline`]; its
    /// [`values`](Self::values) are their medians.
    pub fn samples(name: impl Into<String>, samples: Vec<Vec<f32>>) -> Self {
        let medians: Vec<f32> = samples
            .iter()
            .map(|s| spread(s).map_or(f32::NAN, |q| q.1))
            .collect();
        Self {
            samples: Some(samples),
            ..Self::new(name, medians)
        }
    }

    /// Prices `(open, high, low, close)`, for a [`Chart3dKind::Candlestick`];
    /// its [`values`](Self::values) are the closes.
    pub fn ohlc(name: impl Into<String>, prices: &[(f32, f32, f32, f32)]) -> Self {
        Self {
            ohlc: Some(prices.iter().map(|p| [p.0, p.1, p.2, p.3]).collect()),
            ..Self::new(name, prices.iter().map(|p| p.3).collect::<Vec<_>>())
        }
    }

    /// Bubbles `[x, y, z, size]`, `y` the value, for a
    /// [`Chart3dKind::Scatter`].
    pub fn bubbles(name: impl Into<String>, bubbles: &[[f32; 4]]) -> Self {
        Self {
            sizes: Some(bubbles.iter().map(|b| b[3]).collect()),
            ..Self::points(
                name,
                &bubbles
                    .iter()
                    .map(|b| [b[0], b[1], b[2]])
                    .collect::<Vec<_>>(),
            )
        }
    }

    /// Points `[x, y, z]`, `y` the value, for a [`Chart3dKind::Scatter`].
    pub fn points(name: impl Into<String>, points: &[[f32; 3]]) -> Self {
        Self {
            x: Some(points.iter().map(|p| p[0]).collect()),
            z: Some(points.iter().map(|p| p[2]).collect()),
            ..Self::new(name, points.iter().map(|p| p[1]).collect::<Vec<_>>())
        }
    }

    pub fn color(mut self, c: [u8; 4]) -> Self {
        self.color = Some(c);
        self
    }
}

/// How a [`Chart3d`] looks. The default is bars in a box 12 across, 5 up
/// and 8 back, on a dark ground.
#[derive(Clone)]
pub struct Chart3dStyle {
    pub kind: Chart3dKind,
    /// The plot's box in world units: across (x), up (y), back (z), its
    /// floor's middle at the origin.
    pub size: [f32; 3],
    /// About how many ticks on the value axis (d3's count).
    pub ticks: usize,
    /// After each value described.
    pub unit: String,
    /// Bars, lines and surfaces coloured by value through this, rather than
    /// by series; a surface without one takes viridis.
    pub ramp: Option<ColorRamp>,
    /// On a dark ground (light text, dark floor), or a light one.
    pub dark: bool,
    pub label_size: f32,
    /// A donut's slice of the smallest parts.
    pub other: String,
    /// A waterfall's last bar.
    pub total: String,
    /// A donut's hole, as a share of its radius: 0 is a pie.
    pub hole: f32,
    /// A calendar's first day's weekday, 0 for the first of
    /// [`weekdays`](Self::weekdays).
    pub first_weekday: usize,
    /// A calendar's rows' names.
    pub weekdays: Vec<String>,
    /// A ridgeline's middle value, described.
    pub median: String,
    /// A candle's open, high, low and close, described.
    pub prices: [String; 4],
}

impl Default for Chart3dStyle {
    fn default() -> Self {
        Self {
            kind: Chart3dKind::Bars,
            size: [12.0, 5.0, 8.0],
            ticks: 5,
            unit: String::new(),
            ramp: None,
            dark: true,
            label_size: 13.0,
            other: "Other".into(),
            total: "Total".into(),
            hole: 0.56,
            first_weekday: 0,
            weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                .map(String::from)
                .to_vec(),
            median: "Median".into(),
            prices: ["Open", "High", "Low", "Close"].map(String::from),
        }
    }
}

/// The categorical palette, light steps and dark, in an order whose
/// neighbours stay apart under colour blindness.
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

fn rgba(h: u32) -> [u8; 4] {
    [(h >> 16) as u8, (h >> 8) as u8, h as u8, 255]
}

fn bytes(c: Color) -> [u8; 4] {
    rgba(c.to_hex())
}

/// The ink of a ground: text, gridlines, axes, the ground itself.
struct Ink {
    text: [u8; 4],
    grid: [u8; 4],
    axis: [u8; 4],
    ground: [u8; 4],
}

impl Ink {
    fn of(dark: bool) -> Ink {
        if dark {
            Ink {
                text: [214, 220, 232, 255],
                grid: [58, 66, 84, 255],
                axis: [120, 128, 145, 255],
                ground: [16, 19, 26, 255],
            }
        } else {
            Ink {
                text: [40, 44, 52, 255],
                grid: [214, 216, 222, 255],
                axis: [150, 155, 165, 255],
                ground: [250, 250, 249, 255],
            }
        }
    }
}

/// A value as a label says it: two places at most, no trailing zeros,
/// 12.9K from ten thousand, a true minus.
fn value_label(v: f32, unit: &str) -> String {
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

/// Ticks as an axis labels them: the places their step needs, K, M or B
/// past a thousand.
fn tick_texts(ticks: &[f32]) -> Vec<String> {
    let step = match ticks[..] {
        [a, b, ..] => (b - a).abs(),
        _ => 1.0,
    };
    let biggest = ticks.iter().fold(0.0f32, |m, t| m.max(t.abs()));
    let k = if biggest >= 1000.0 {
        ((biggest.log10() / 3.0).floor() as i32).min(3)
    } else {
        0
    };
    let d = tick_decimals(step / 1000f32.powi(k));
    ticks
        .iter()
        .map(|&t| {
            let n = t / 1000f32.powi(k);
            let digits = format!("{:.d$}", n.abs());
            let sign = if n < 0.0 && digits.chars().any(|c| ('1'..='9').contains(&c)) {
                "−"
            } else {
                ""
            };
            format!("{sign}{digits}{}", ["", "K", "M", "B"][k as usize])
        })
        .collect()
}

fn finite(v: Option<&f32>) -> Option<f32> {
    v.copied().filter(|v| v.is_finite())
}

/// The finite of `values`, sorted.
fn sorted(values: &[f32]) -> Vec<f32> {
    let mut v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    v.sort_by(f32::total_cmp);
    v
}

/// The lower quartile, median and upper quartile of `values` (d3's
/// `quantile`, R's type 7), and how many; `None` for none.
fn spread(values: &[f32]) -> Option<(f32, f32, f32, usize)> {
    let v = sorted(values);
    if v.is_empty() {
        return None;
    }
    let q = |p: f32| {
        let at = (v.len() - 1) as f32 * p;
        let (i, f) = (at.floor() as usize, at.fract());
        if i + 1 < v.len() {
            v[i] + (v[i + 1] - v[i]) * f
        } else {
            v[i]
        }
    };
    Some((q(0.25), q(0.5), q(0.75), v.len()))
}

/// A histogram's bins of `series`' values, as d3's `bin` takes them: a
/// step from Sturges' count over their extent, edges every step from below
/// the lowest to past the highest. The bins' names, and their counts as a
/// series.
fn bins(series: Option<&Series3d>) -> (Vec<String>, Vec<Series3d>) {
    let Some(s) = series else {
        return (vec![], vec![]);
    };
    let mut v: Vec<f32> = s.values.iter().copied().filter(|v| v.is_finite()).collect();
    v.sort_by(f32::total_cmp);
    let (a, b) = match (v.first(), v.last()) {
        (Some(&a), Some(&b)) if b > a => (a, b),
        (Some(&a), _) => (a - 0.5, a + 0.5),
        _ => {
            return (
                vec![],
                vec![Series3d::new(s.name.clone(), Vec::<f32>::new())],
            )
        }
    };
    let count = (v.len() as f32).log2().ceil() as usize + 1;
    let step = crate::math::tick_step(a, b, count);
    let edge = |i: i64| {
        if step < 1.0 {
            (i as f64 / (1.0 / step as f64).round()) as f32
        } else {
            (i as f64 * step as f64) as f32
        }
    };
    let (first, last) = ((a / step).floor() as i64, (b / step).ceil() as i64);
    let last = if last == first { last + 1 } else { last };
    let (mut names, mut counts) = (vec![], vec![]);
    for i in first..last {
        let (lo, hi) = (edge(i), edge(i + 1));
        let end = i + 1 == last;
        counts.push(
            v.iter()
                .filter(|&&x| x >= lo && (x < hi || (end && x <= hi)))
                .count() as f32,
        );
        names.push(format!("{}–{}", value_label(lo, ""), value_label(hi, "")));
    }
    (names, vec![Series3d::new(s.name.clone(), counts)])
}

/// What one instance of the data layer stands for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
    series: usize,
    index: usize,
}

/// A chart in three dimensions: its layers, what they stand for, and a
/// floor (and a surface) for the scene.
pub struct Chart3d {
    /// Gridlines, axes and drops: under the data.
    pub grid: SegmentMarks,
    pub bars: ShapeMarks,
    pub slices: PolygonMarks,
    pub lines: SegmentMarks,
    pub points: PointMarks,
    pub labels: TextLabels,
    kind: Chart3dKind,
    size: [f32; 3],
    categories: Vec<String>,
    series: Vec<Series3d>,
    unit: String,
    rows: Vec<Row>,
    colors: Vec<[u8; 4]>,
    ink: Ink,
    surface: Option<Object3D>,
    floor: bool,
    total: f32,
    median: String,
    prices: [String; 4],
}

impl Chart3d {
    /// `series` over `categories`, as `style` says (see [`Chart3dKind`]),
    /// labelled in `font`.
    pub fn new(
        categories: &[&str],
        series: &[Series3d],
        style: &Chart3dStyle,
        font: CaptionFont,
    ) -> Self {
        // A histogram is bars of its bins' counts; a waterfall, of its
        // changes and their total.
        let (names, data);
        let (categories, series) = match style.kind {
            Chart3dKind::Histogram => {
                let (n, d) = bins(series.first());
                (names, data) = (n, d);
                (
                    names.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                    &data[..],
                )
            }
            Chart3dKind::Waterfall if !categories.is_empty() || !series.is_empty() => {
                let first = series
                    .first()
                    .cloned()
                    .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
                let mut n: Vec<String> = categories.iter().map(|c| c.to_string()).collect();
                n.resize(n.len().max(first.values.len()), String::new());
                let mut v: Vec<f32> = (0..n.len())
                    .map(|i| finite(first.values.get(i)).unwrap_or(0.0))
                    .collect();
                let total: f32 = v.iter().sum();
                n.push(style.total.clone());
                v.push(total);
                names = n;
                data = vec![Series3d { values: v, ..first }];
                (
                    names.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                    &data[..],
                )
            }
            Chart3dKind::Calendar => {
                // Days into weeks: a series per weekday, a category per week.
                let first = series
                    .first()
                    .cloned()
                    .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
                let offset = style.first_weekday % 7;
                let weeks = (first.values.len() + offset).div_ceil(7).max(1);
                let mut rows = vec![vec![f32::NAN; weeks]; 7];
                for (d, v) in first.values.iter().enumerate() {
                    rows[(d + offset) % 7][(d + offset) / 7] = *v;
                }
                names = (1..=weeks).map(|w| format!("W{w}")).collect();
                data = rows
                    .into_iter()
                    .enumerate()
                    .map(|(k, v)| {
                        Series3d::new(style.weekdays.get(k).cloned().unwrap_or_default(), v)
                    })
                    .collect();
                (
                    names.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                    &data[..],
                )
            }
            _ => (categories.to_vec(), series),
        };
        // A calendar is columns coloured by value.
        let calendar;
        let style = if style.kind == Chart3dKind::Calendar {
            calendar = Chart3dStyle {
                kind: Chart3dKind::Bars,
                ramp: style.ramp.clone().or_else(|| ColorRamp::named("blues")),
                ..style.clone()
            };
            &calendar
        } else {
            style
        };
        let categories = &categories[..];
        let n = series
            .iter()
            .map(|s| s.values.len())
            .max()
            .unwrap_or(0)
            .max(categories.len());
        let mut chart = Chart3d {
            grid: SegmentMarks::new(),
            bars: ShapeMarks::new(&BoxGeometry::new(1.0, 1.0, 1.0)),
            slices: PolygonMarks::new(),
            lines: SegmentMarks::new(),
            points: PointMarks::new(),
            labels: TextLabels::new(font),
            kind: style.kind,
            size: style.size,
            categories: (0..n)
                .map(|i| categories.get(i).map_or(String::new(), |c| c.to_string()))
                .collect(),
            series: series.to_vec(),
            unit: style.unit.clone(),
            rows: vec![],
            colors: vec![],
            ink: Ink::of(style.dark),
            surface: None,
            floor: !matches!(
                style.kind,
                Chart3dKind::Donut | Chart3dKind::Funnel | Chart3dKind::Rose
            ),
            total: 0.0,
            median: style.median.clone(),
            prices: style.prices.clone(),
        };
        chart.labels.font_size = style.label_size;
        chart.labels.halo_width = 2.0;
        chart.labels.halo_color = chart.ink.ground;
        let mut b = Build::new(&chart, style);
        match style.kind {
            Chart3dKind::Donut => b.donut(&mut chart, style),
            Chart3dKind::Treemap => b.treemap(&mut chart, style),
            Chart3dKind::Funnel => b.funnel(&mut chart, style),
            Chart3dKind::Rose => b.rose(&mut chart),
            Chart3dKind::Scatter => b.scatter(&mut chart),
            Chart3dKind::Ridgeline => b.ridges(&mut chart),
            Chart3dKind::Candlestick => b.candles(&mut chart, style),
            _ => b.over_categories(&mut chart, style),
        }
        b.finish(&mut chart);
        chart
    }

    /// Every layer, to draw over the scene in this order.
    pub fn layers(&mut self) -> Vec<&mut dyn Mark> {
        vec![
            &mut self.grid,
            &mut self.bars,
            &mut self.slices,
            &mut self.lines,
            &mut self.points,
            &mut self.labels,
        ]
    }

    /// The layer whose instances are the data — bars, slices, or the
    /// points of lines and scatter plots — to pick from.
    pub fn data(&mut self) -> &mut dyn Mark {
        match self.kind {
            Chart3dKind::Bars
            | Chart3dKind::StackedBars
            | Chart3dKind::Waterfall
            | Chart3dKind::Histogram
            | Chart3dKind::Funnel
            | Chart3dKind::Ridgeline
            | Chart3dKind::Candlestick => &mut self.bars,
            Chart3dKind::Donut | Chart3dKind::Treemap | Chart3dKind::Rose => &mut self.slices,
            _ => &mut self.points,
        }
    }

    /// Places the labels for `view`: after the camera moves, before drawing.
    pub fn place(&mut self, view: &MarkView) {
        self.labels.place(view);
    }

    /// Adds a floor under the plot and, for a surface, its mesh. Light the
    /// scene: both are lit materials.
    pub fn add_to(&mut self, scene: &mut Scene) {
        if self.floor {
            let [w, _, d] = self.size;
            let g = self.ink.ground;
            let lift = |c: u8| c.saturating_add(if self.ink.ground[0] < 128 { 12 } else { 0 });
            let shade = if g[0] < 128 {
                [lift(g[0]), lift(g[1]), lift(g[2]) + 6]
            } else {
                [236, 236, 233]
            };
            let mut m = StandardMaterial::new(Color::from_hex(
                (shade[0] as u32) << 16 | (shade[1] as u32) << 8 | shade[2] as u32,
            ));
            m.roughness = 1.0;
            let mut f = Object3D::mesh(Mesh::new(PlaneGeometry::new(w + 1.6, d + 1.6), m.into()));
            f.rotate_x(-std::f32::consts::FRAC_PI_2);
            f.position = Vector3::new(0.0, -0.02, 0.0);
            scene.add(f);
        }
        if let Some(s) = self.surface.take() {
            scene.add(s);
        }
    }

    /// A camera on the plot from the front left and above, `aspect` wide.
    pub fn camera(&self, aspect: f32) -> PerspectiveCamera {
        let [w, h, d] = self.size;
        let r = (w * w + h * h + d * d).sqrt();
        let mut c = PerspectiveCamera::new(34.0, aspect, 0.1, r * 20.0);
        let (eye, at) = match self.kind {
            Chart3dKind::Donut => (Vector3::new(0.0, r * 0.95, r * 1.25), 0.0),
            // (a rose's wedges are mostly well inside its largest)
            Chart3dKind::Rose => (Vector3::new(0.0, r * 0.62, r * 0.78), 0.0),
            // A funnel from the front, a little above.
            Chart3dKind::Funnel => (Vector3::new(0.0, h * 0.5 + r * 0.22, r * 1.35), h * 0.5),
            _ => (Vector3::new(-0.55 * r, 0.75 * r, 1.15 * r), h * 0.32),
        };
        c.position = eye;
        c.look_at(Vector3::new(0.0, at, 0.0));
        c
    }

    /// What instance `index` of the [`data`](Self::data) layer stands for,
    /// as a readout says it: its category and series, and its value (and
    /// share, of a donut; where it is, on a scatter plot).
    pub fn describe(&self, index: usize) -> Option<String> {
        let Row {
            series: k,
            index: i,
        } = *self.rows.get(index)?;
        let s = &self.series[k];
        let v = finite(s.values.get(i))?;
        let cat = self.categories.get(i).filter(|c| !c.is_empty());
        Some(match self.kind {
            Chart3dKind::Donut | Chart3dKind::Treemap | Chart3dKind::Funnel => {
                let share = if self.total > 0.0 {
                    v / self.total * 100.0
                } else {
                    0.0
                };
                format!(
                    "{}: {} · {share:.0}%",
                    cat.map_or("", |c| c),
                    value_label(v, &self.unit)
                )
            }
            Chart3dKind::Scatter => {
                let at =
                    |c: &Option<Vec<f32>>| c.as_ref().and_then(|c| finite(c.get(i))).unwrap_or(0.0);
                let head = cat.map_or_else(|| s.name.clone(), |c| format!("{c} · {}", s.name));
                format!(
                    "{head}: {}, {}, {}",
                    value_label(at(&s.x), ""),
                    value_label(v, &self.unit),
                    value_label(at(&s.z), "")
                )
            }
            Chart3dKind::Ridgeline => {
                let set = s
                    .samples
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .map_or(&[][..], |v| &v[..]);
                let (q1, med, q3, count) = spread(set)?;
                format!(
                    "{}: {} {} · {} – {} · n {count}",
                    cat.map_or("", |c| c),
                    self.median,
                    value_label(med, &self.unit),
                    value_label(q1, ""),
                    value_label(q3, &self.unit)
                )
            }
            Chart3dKind::Candlestick => {
                let p = s.ohlc.as_ref().and_then(|o| o.get(i))?;
                let what = match (cat, self.series.len()) {
                    (Some(c), 1) => c.clone(),
                    (Some(c), _) => format!("{c} · {}", s.name),
                    (None, _) => s.name.clone(),
                };
                let said: Vec<String> = self
                    .prices
                    .iter()
                    .zip(p)
                    .map(|(w, v)| format!("{w} {}", value_label(*v, &self.unit)))
                    .collect();
                format!("{what}: {}", said.join(", "))
            }
            Chart3dKind::Waterfall if i + 1 < s.values.len() => {
                let run: f32 = s.values[..=i].iter().sum();
                let sign = if v > 0.0 { "+" } else { "" };
                format!(
                    "{}: {sign}{} → {}",
                    cat.map_or("", |c| c),
                    value_label(v, &self.unit),
                    value_label(run, &self.unit)
                )
            }
            _ => {
                let what = match (cat, self.series.len()) {
                    (Some(c), 1) => c.clone(),
                    (Some(c), _) => format!("{c} · {}", s.name),
                    (None, _) => s.name.clone(),
                };
                format!("{what}: {}", value_label(v, &self.unit))
            }
        })
    }

    /// Raises instance `index` of the [`data`](Self::data) layer by dimming
    /// the rest toward the ground; `None` shows all as they were.
    pub fn highlight(&mut self, index: Option<usize>) {
        let g = self.ink.ground;
        // (a ridge is many bars: all that stand for the same are raised)
        let same = index.and_then(|i| self.rows.get(i).copied());
        let colors: Vec<[u8; 4]> = self
            .colors
            .iter()
            .enumerate()
            .map(|(j, c)| {
                if index
                    .is_none_or(|i| i == j || (same.is_some() && self.rows.get(j).copied() == same))
                {
                    *c
                } else {
                    let mix = |a: u8, b: u8| (a as f32 * 0.35 + b as f32 * 0.65) as u8;
                    [mix(c[0], g[0]), mix(c[1], g[1]), mix(c[2], g[2]), c[3]]
                }
            })
            .collect();
        match self.kind {
            Chart3dKind::Bars
            | Chart3dKind::StackedBars
            | Chart3dKind::Waterfall
            | Chart3dKind::Histogram
            | Chart3dKind::Funnel
            | Chart3dKind::Ridgeline
            | Chart3dKind::Candlestick => self.bars.set_colors(&colors),
            Chart3dKind::Donut | Chart3dKind::Treemap | Chart3dKind::Rose => {
                self.slices.set_colors(&colors)
            }
            _ => self.points.set_colors(&colors),
        }
    }
}

/// Segments from, to, and their colours.
type Lines = (Vec<[f64; 3]>, Vec<[f64; 3]>, Vec<[u8; 4]>);

/// What building a chart collects before handing it to the layers.
struct Build {
    grid: Lines,
    labels: Vec<TextLabel>,
    text: [u8; 4],
    paints: Vec<[u8; 4]>,
}

impl Build {
    fn new(chart: &Chart3d, style: &Chart3dStyle) -> Build {
        let paints = chart
            .series
            .iter()
            .enumerate()
            .map(|(k, s)| {
                s.color.unwrap_or_else(|| {
                    let (l, d) = PALETTE[k % PALETTE.len()];
                    rgba(if style.dark { d } else { l })
                })
            })
            .collect();
        Build {
            grid: (vec![], vec![], vec![]),
            labels: vec![],
            text: chart.ink.text,
            paints,
        }
    }

    fn line(&mut self, a: [f32; 3], b: [f32; 3], c: [u8; 4]) {
        let f = |p: [f32; 3]| [p[0] as f64, p[1] as f64, p[2] as f64];
        self.grid.0.push(f(a));
        self.grid.1.push(f(b));
        self.grid.2.push(c);
    }

    fn label(&mut self, at: [f32; 3], text: impl Into<String>, anchor: LabelAnchor) {
        let mut l = TextLabel::new([at[0] as f64, at[1] as f64, at[2] as f64], text);
        l.anchor = anchor;
        l.color = self.text;
        self.labels.push(l);
    }

    fn finish(self, chart: &mut Chart3d) {
        let (a, b, c) = self.grid;
        chart.grid.set_segments(&a, &b);
        chart.grid.set_widths(&vec![1.0; a.len()]);
        chart.grid.set_colors(&c);
        chart.labels.set_labels(self.labels);
    }

    /// A key high on the right of the back wall: a dot and a name per
    /// series, a line apart; the dots' places and colours, for a points
    /// layer.
    fn key(&mut self, chart: &Chart3d, series: &[Series3d]) -> (Vec<[f64; 3]>, Vec<[u8; 4]>) {
        let [w, h, d] = chart.size;
        let (mut pos, mut colors) = (vec![], vec![]);
        for (k, s) in series.iter().enumerate() {
            let at = [w / 2.0 + 0.7, h * (1.05 - 0.17 * k as f32), -d / 2.0];
            self.label(at, s.name.clone(), LabelAnchor::Right);
            pos.push([at[0] as f64 - 0.3, at[1] as f64, at[2] as f64]);
            colors.push(self.paints[k]);
        }
        (pos, colors)
    }

    /// The value axis on the back and left walls, from `y`'s ticks: each a
    /// line along both walls, labelled at the left wall's front edge.
    fn walls(&mut self, chart: &Chart3d, y: &ScaleLinear, count: usize) {
        let [w, h, d] = chart.size;
        let (x0, x1, z0, z1) = (-w / 2.0, w / 2.0, -d / 2.0, d / 2.0);
        let (grid, axis) = (chart.ink.grid, chart.ink.axis);
        let ticks = y.ticks(count);
        for (t, text) in ticks.iter().zip(tick_texts(&ticks)) {
            let at = y.get(*t);
            if at > 0.001 {
                self.line([x0, at, z0], [x1, at, z0], grid);
                self.line([x0, at, z0], [x0, at, z1], grid);
            }
            self.label([x0 - 0.25, at, z1], text, LabelAnchor::Left);
        }
        // The back left corner, and the floor's edges.
        self.line([x0, 0.0, z0], [x0, h, z0], axis);
        for (a, b) in [
            ([x0, 0.0, z0], [x1, 0.0, z0]),
            ([x1, 0.0, z0], [x1, 0.0, z1]),
            ([x1, 0.0, z1], [x0, 0.0, z1]),
            ([x0, 0.0, z1], [x0, 0.0, z0]),
        ] {
            self.line(a, b, axis);
        }
    }

    /// Bars, stacked bars, lines and surfaces: the categories across, the
    /// series' rows going back.
    fn over_categories(&mut self, chart: &mut Chart3d, style: &Chart3dStyle) {
        let [w, h, d] = chart.size;
        let (x0, z0) = (-w / 2.0, -d / 2.0);
        let n = chart.categories.len();
        let m = chart.series.len().max(1);
        let kind = chart.kind;
        let stacked = kind == Chart3dKind::StackedBars;
        let waterfall = kind == Chart3dKind::Waterfall;
        let series = chart.series.clone();
        let value = |k: usize, i: usize| finite(series[k].values.get(i));

        // Each series' part of each category: d3's diverging stack, or
        // from zero.
        let mut parts = vec![vec![None; n]; series.len()];
        if waterfall {
            // From the running total to the next; the total from zero.
            let mut run = 0.0;
            for (i, part) in parts[0].iter_mut().enumerate() {
                let Some(v) = value(0, i) else { continue };
                if i + 1 == n {
                    *part = Some((0.0, v));
                } else {
                    *part = Some((run, run + v));
                    run += v;
                }
            }
        }
        for i in (0..n).filter(|_| !waterfall) {
            let (mut up, mut down) = (0.0f32, 0.0f32);
            for (k, row) in parts.iter_mut().enumerate() {
                let Some(v) = value(k, i) else { continue };
                row[i] = Some(if !stacked {
                    (0.0, v)
                } else if v >= 0.0 {
                    up += v;
                    (up - v, up)
                } else {
                    down += v;
                    (down - v, down)
                });
            }
        }
        let (mut lo, mut hi) = (0.0f32, f32::NEG_INFINITY);
        for row in &parts {
            for &(a, b) in row.iter().flatten() {
                (lo, hi) = (lo.min(a.min(b)), hi.max(a.max(b)));
            }
        }
        if kind == Chart3dKind::Surface || kind == Chart3dKind::Lines {
            lo = parts
                .iter()
                .flatten()
                .flatten()
                .fold(f32::INFINITY, |m, p| m.min(p.1));
        }
        if !hi.is_finite() || !lo.is_finite() {
            (lo, hi) = (0.0, 1.0);
        }
        if hi - lo < 1e-6 {
            hi = lo + 1.0;
        }
        let y = ScaleLinear::new([lo, hi], [0.0, h]).nice(style.ticks);
        self.walls(chart, &y, style.ticks);
        let by_value = |v: f32| -> Option<[u8; 4]> {
            let ramp = style.ramp.as_ref()?;
            let [a, b] = y.domain();
            Some(bytes(
                ramp.at(((v - a) / (b - a).max(1e-6)).clamp(0.0, 1.0)),
            ))
        };

        // Across: bands for bars, evenly spaced points for lines and
        // surfaces. Going back: a row per series (one, stacked).
        let point = |i: usize| {
            if n < 2 {
                0.0
            } else {
                x0 + 0.4 + (w - 0.8) * i as f32 / (n - 1) as f32
            }
        };
        let bands = ScaleBand::new(n, [x0, x0 + w]).padding(if kind == Chart3dKind::Histogram {
            0.03
        } else {
            0.22
        });
        let across = |i: usize| match kind {
            Chart3dKind::Lines | Chart3dKind::Surface => point(i),
            _ => bands.get(i) + bands.bandwidth() / 2.0,
        };
        let one_row = stacked || waterfall || kind == Chart3dKind::Histogram;
        let rows_n = if one_row { 1 } else { m };
        let rows = ScaleBand::new(rows_n, [z0, z0 + d]).padding(0.25);
        let back = |k: usize| {
            if kind == Chart3dKind::Surface {
                z0 + 0.4 + (d - 0.8) * k as f32 / (m.max(2) - 1) as f32
            } else {
                rows.get(if one_row { 0 } else { k }) + rows.bandwidth() / 2.0
            }
        };

        // The categories along the front, as many as have room.
        let every = (n as f32 / (w / 1.1)).ceil().max(1.0) as usize;
        for i in (0..n).step_by(every) {
            let c = chart.categories[i].clone();
            if !c.is_empty() {
                self.label([across(i), 0.0, d / 2.0 + 0.35], c, LabelAnchor::Below);
            }
        }
        // Each row named at its right end (a surface's rows are a grid's,
        // read from the readout); a stack's series in a key.
        let mut key = (vec![], vec![]);
        if kind != Chart3dKind::Surface && !one_row {
            for (k, s) in series.iter().enumerate() {
                self.label(
                    [w / 2.0 + 0.3, 0.0, back(k)],
                    s.name.clone(),
                    LabelAnchor::Right,
                );
            }
        } else if stacked && m > 1 {
            key = self.key(chart, &series);
        }

        match kind {
            Chart3dKind::Lollipop => {
                // A stem from the floor's zero, a dot at the value.
                let (mut from, mut to, mut stems) = (vec![], vec![], vec![]);
                let (mut pos, mut colors) = (vec![], vec![]);
                let zero = y.get(0.0f32.clamp(y.domain()[0], y.domain()[1])) as f64;
                for (k, row) in parts.iter().enumerate() {
                    for (i, p) in row.iter().enumerate() {
                        let Some((_, v)) = *p else { continue };
                        let (x, z) = (across(i) as f64, back(k) as f64);
                        let top = y.get(v) as f64;
                        let c = by_value(v).unwrap_or(self.paints[k]);
                        from.push([x, zero, z]);
                        to.push([x, top, z]);
                        stems.push(c);
                        pos.push([x, top, z]);
                        colors.push(c);
                        chart.rows.push(Row {
                            series: k,
                            index: i,
                        });
                    }
                }
                chart.lines.set_segments(&from, &to);
                chart.lines.set_widths(&vec![2.5; from.len()]);
                chart.lines.set_colors(&stems);
                chart.points.set_positions(&pos);
                chart.points.set_radii(&vec![6.0; pos.len()]);
                chart.points.set_colors(&colors);
                chart.points.stroke_width = 1.5;
                chart.points.stroke_color = chart.ink.ground;
                chart.colors = colors;
            }
            Chart3dKind::Bars
            | Chart3dKind::StackedBars
            | Chart3dKind::Waterfall
            | Chart3dKind::Histogram => {
                let thick = if kind == Chart3dKind::Histogram {
                    bands.bandwidth()
                } else {
                    bands.bandwidth().min(if one_row { 1.4 } else { 1.0 })
                };
                let deep = if one_row {
                    thick.min(1.4)
                } else {
                    rows.bandwidth().min(1.0).min(thick * 1.4)
                };
                let (gain, loss) = (self.paints[0], {
                    let (l, d) = PALETTE[7];
                    rgba(if style.dark { d } else { l })
                });
                let (mut pos, mut scale, mut colors) = (vec![], vec![], vec![]);
                for (k, row) in parts.iter().enumerate() {
                    for (i, p) in row.iter().enumerate() {
                        let Some((a, b)) = *p else { continue };
                        let (ya, yb) = (y.get(a), y.get(b));
                        // A sliver of air between stacked parts.
                        let gap = if stacked { 0.03 } else { 0.0 };
                        let tall = ((yb - ya).abs() - gap).max(0.004);
                        pos.push([across(i) as f64, ((ya + yb) / 2.0) as f64, back(k) as f64]);
                        scale.push([thick, tall, deep]);
                        colors.push(if waterfall {
                            if i + 1 == n {
                                chart.ink.axis
                            } else if b >= a {
                                gain
                            } else {
                                loss
                            }
                        } else {
                            by_value(b - a)
                                .filter(|_| !stacked)
                                .unwrap_or(self.paints[k])
                        });
                        chart.rows.push(Row {
                            series: k,
                            index: i,
                        });
                    }
                }
                chart.bars.set_positions(&pos);
                chart.bars.set_scales(&scale);
                chart.bars.set_colors(&colors);
                chart.colors = colors;
                if !key.0.is_empty() {
                    chart.points.set_positions(&key.0);
                    chart.points.set_radii(&vec![5.0; key.0.len()]);
                    chart.points.set_colors(&key.1);
                }
            }
            Chart3dKind::Lines => {
                let mut paths: Vec<Vec<[f64; 3]>> = vec![];
                let mut path_colors = vec![];
                let (mut pos, mut colors) = (vec![], vec![]);
                for k in 0..series.len() {
                    let mut run: Vec<[f64; 3]> = vec![];
                    for i in 0..n {
                        match value(k, i) {
                            Some(v) => {
                                let p = [across(i), y.get(v), back(k)];
                                run.push([p[0] as f64, p[1] as f64, p[2] as f64]);
                                pos.push(run[run.len() - 1]);
                                colors.push(by_value(v).unwrap_or(self.paints[k]));
                                chart.rows.push(Row {
                                    series: k,
                                    index: i,
                                });
                                // A drop to the floor: where on it the point is.
                                let mut drop = chart.ink.grid;
                                drop[3] = 160;
                                self.line(p, [p[0], 0.0, p[2]], drop);
                            }
                            None if !run.is_empty() => {
                                paths.push(std::mem::take(&mut run));
                                path_colors.push(self.paints[k]);
                            }
                            None => {}
                        }
                    }
                    if !run.is_empty() {
                        paths.push(run);
                        path_colors.push(self.paints[k]);
                    }
                }
                chart.lines.set_paths(&paths);
                chart.lines.set_path_colors(&path_colors);
                chart.lines.set_path_widths(&vec![3.0; paths.len()]);
                chart.points.set_positions(&pos);
                chart.points.set_radii(&vec![4.5; pos.len()]);
                chart.points.set_colors(&colors);
                chart.points.stroke_width = 1.5;
                chart.points.stroke_color = chart.ink.ground;
                chart.colors = colors;
            }
            Chart3dKind::Surface => {
                let ramp = style
                    .ramp
                    .clone()
                    .or_else(|| ColorRamp::named("viridis"))
                    .expect("viridis is a named ramp");
                let [a, b] = y.domain();
                let t = |v: f32| ((v - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
                let (mut verts, mut cols) = (vec![], vec![]);
                let mut wires: Vec<Vec<[f64; 3]>> = vec![];
                for k in 0..m {
                    let mut wire = vec![];
                    for i in 0..n {
                        // (a hole in the grid reads as the lowest value)
                        let v = value(k, i).unwrap_or(a);
                        let p = [across(i), y.get(v), back(k)];
                        verts.extend(p);
                        cols.extend(ramp.at(t(v)).to_array());
                        wire.push([p[0] as f64, p[1] as f64 + 0.012, p[2] as f64]);
                    }
                    wires.push(wire);
                }
                for i in 0..n {
                    wires.push((0..m).map(|k| wires[k][i]).collect());
                }
                let mut idx = vec![];
                for k in 0..m.saturating_sub(1) {
                    for i in 0..n.saturating_sub(1) {
                        let q = |kk: usize, ii: usize| (kk * n + ii) as u32;
                        idx.extend([q(k, i), q(k + 1, i), q(k, i + 1)]);
                        idx.extend([q(k, i + 1), q(k + 1, i), q(k + 1, i + 1)]);
                    }
                }
                let mut g = BufferGeometry::new();
                g.set_attribute("position", BufferAttribute::new(verts, 3));
                g.set_attribute("color", BufferAttribute::new(cols, 3));
                g.set_index(idx);
                crate::utils::compute_vertex_normals(&mut g);
                let mut mat = StandardMaterial::new(Color::from_hex(0xffffff));
                mat.roughness = 0.75;
                // (three.js's `DoubleSide`: seen from under too)
                mat.side = 2;
                chart.surface = Some(Object3D::mesh(Mesh::new(g, mat.into())));
                let mut wire = chart.ink.ground;
                wire[3] = 110;
                chart.lines.set_paths(&wires);
                chart.lines.set_path_colors(&vec![wire; wires.len()]);
                chart.lines.set_path_widths(&vec![1.0; wires.len()]);
            }
            _ => {}
        }
    }

    /// Points in a box of three axes, gridlines on the floor and the back
    /// and left walls.
    fn scatter(&mut self, chart: &mut Chart3d) {
        let [w, h, d] = chart.size;
        let (x0, x1, z0, z1) = (-w / 2.0, w / 2.0, -d / 2.0, d / 2.0);
        let series = chart.series.clone();
        let extent = |f: &dyn Fn(&Series3d, usize) -> Option<f32>| {
            let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
            for s in &series {
                for i in 0..s.values.len() {
                    if let Some(v) = f(s, i) {
                        (a, b) = (a.min(v), b.max(v));
                    }
                }
            }
            if !a.is_finite() {
                (a, b) = (0.0, 1.0);
            }
            if b - a < 1e-6 {
                (a, b) = (a - 1.0, b + 1.0);
            }
            [a, b]
        };
        let xv = |s: &Series3d, i: usize| s.x.as_ref().and_then(|x| finite(x.get(i)));
        let zv = |s: &Series3d, i: usize| s.z.as_ref().and_then(|z| finite(z.get(i)));
        let yv = |s: &Series3d, i: usize| finite(s.values.get(i));
        let sx = ScaleLinear::new(extent(&xv), [x0, x1]).nice(6);
        let sy = ScaleLinear::new(extent(&yv), [0.0, h]).nice(5);
        // (larger going back)
        let sz = ScaleLinear::new(extent(&zv), [z1, z0]).nice(5);
        self.walls(chart, &sy, 5);
        let grid = chart.ink.grid;
        let tx = sx.ticks(6);
        for (t, text) in tx.iter().zip(tick_texts(&tx)) {
            let at = sx.get(*t);
            self.line([at, 0.0, z0], [at, 0.0, z1], grid);
            self.line([at, 0.0, z0], [at, h, z0], grid);
            self.label([at, 0.0, z1 + 0.3], text, LabelAnchor::Below);
        }
        let tz = sz.ticks(5);
        for (t, text) in tz.iter().zip(tick_texts(&tz)) {
            let at = sz.get(*t);
            self.line([x0, 0.0, at], [x1, 0.0, at], grid);
            self.line([x0, 0.0, at], [x0, h, at], grid);
            self.label([x1 + 0.3, 0.0, at], text, LabelAnchor::Right);
        }
        let (mut pos, mut colors) = (vec![], vec![]);
        for (k, s) in series.iter().enumerate() {
            for i in 0..s.values.len() {
                let (Some(x), Some(y), Some(z)) = (xv(s, i), yv(s, i), zv(s, i)) else {
                    continue;
                };
                pos.push([sx.get(x) as f64, sy.get(y) as f64, sz.get(z) as f64]);
                colors.push(self.paints[k]);
                chart.rows.push(Row {
                    series: k,
                    index: i,
                });
            }
        }
        // A key for two or more series, high on the right: after the data,
        // so a pick's index is still a point's.
        if series.len() > 1 {
            let (p, c) = self.key(chart, &series);
            pos.extend(p);
            colors.extend(c);
        }
        // A bubble's area its size (d3's `scaleSqrt`), the biggest 16
        // pixels across its middle; the key's dots as dots.
        let biggest = chart
            .rows
            .iter()
            .filter_map(|r| {
                series[r.series]
                    .sizes
                    .as_ref()
                    .and_then(|s| finite(s.get(r.index)))
            })
            .fold(0.0f32, f32::max);
        let radii: Vec<f32> = (0..pos.len())
            .map(|j| {
                let size = chart.rows.get(j).and_then(|r| {
                    series[r.series]
                        .sizes
                        .as_ref()
                        .and_then(|s| finite(s.get(r.index)))
                });
                match size {
                    Some(v) if biggest > 0.0 => {
                        crate::math::ScalePow::new([0.0, biggest], [0.0, 16.0], 0.5)
                            .get(v.max(0.0))
                            .max(2.5)
                    }
                    _ => 5.0,
                }
            })
            .collect();
        if biggest > 0.0 {
            // (bubbles overlap: see through them)
            for c in colors.iter_mut().take(chart.rows.len()) {
                c[3] = 200;
            }
        }
        chart.points.set_positions(&pos);
        chart.points.set_radii(&radii);
        chart.points.set_colors(&colors);
        chart.points.stroke_width = 1.0;
        chart.points.stroke_color = chart.ink.ground;
        chart.colors = colors;
    }

    /// Wedges of one angle round the middle, each series' part a band out
    /// from the last, extruded; areas by value (d3's `scaleRadial`).
    fn rose(&mut self, chart: &mut Chart3d) {
        let [w, h, d] = chart.size;
        let n = chart.categories.len();
        let series = chart.series.clone();
        let part = |k: usize, i: usize| finite(series[k].values.get(i)).unwrap_or(0.0).max(0.0);
        let most = (0..n)
            .map(|i| (0..series.len()).map(|k| part(k, i)).sum::<f32>())
            .fold(0.0, f32::max)
            .max(1e-6);
        let big = w.min(d) / 2.0 * 0.85;
        let rad = |v: f32| big * (v / most).max(0.0).sqrt();
        let tall = (h * 0.1).max(0.2);
        let tau = std::f32::consts::TAU;
        // (ground `[x, y]` is world `(x, -y)`: `y` runs back)
        let at = |r: f32, a: f32| [(r * (a * tau).sin()) as f64, (r * (a * tau).cos()) as f64];
        let (mut features, mut colors) = (vec![], vec![]);
        let pad = 0.003;
        for i in 0..n {
            let (a0, a1) = (
                (i as f32 - 0.5) / n as f32 + pad,
                (i as f32 + 0.5) / n as f32 - pad,
            );
            let steps = (((a1 - a0) * 96.0).ceil() as usize).max(2);
            let mut sum = 0.0;
            for (k, &paint) in self.paints.iter().enumerate().take(series.len()) {
                let v = part(k, i);
                if v <= 0.0 {
                    continue;
                }
                let (r0, r1) = (rad(sum), rad(sum + v));
                sum += v;
                let mut ring: Vec<[f64; 2]> = (0..=steps)
                    .map(|s| at(r1, a0 + (a1 - a0) * s as f32 / steps as f32))
                    .collect();
                if r0 > 1e-3 {
                    ring.extend(
                        (0..=steps)
                            .rev()
                            .map(|s| at(r0, a0 + (a1 - a0) * s as f32 / steps as f32)),
                    );
                } else {
                    ring.push([0.0, 0.0]);
                }
                features.push(PolygonFeature::new(ring));
                colors.push(paint);
                chart.rows.push(Row {
                    series: k,
                    index: i,
                });
            }
            let p = at(rad(sum).max(big * 0.3) + 0.35, i as f32 / n as f32);
            let anchor = if p[0] > 0.05 {
                LabelAnchor::Right
            } else if p[0] < -0.05 {
                LabelAnchor::Left
            } else {
                LabelAnchor::Center
            };
            self.label(
                [p[0] as f32, tall, -p[1] as f32],
                chart.categories[i].clone(),
                anchor,
            );
        }
        chart.slices.set_polygons(&features, 0.0);
        chart.slices.set_elevations(&vec![tall; features.len()]);
        chart.slices.set_colors(&colors);
        chart.colors = colors;
    }

    /// The first series as discs stacked down from the top, each as wide as
    /// its value, named and shared at the right.
    fn funnel(&mut self, chart: &mut Chart3d, style: &Chart3dStyle) {
        let [w, h, d] = chart.size;
        let first = chart
            .series
            .first()
            .cloned()
            .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
        let n = chart.categories.len().max(first.values.len());
        chart.categories.resize(n, String::new());
        let values: Vec<f32> = (0..n)
            .map(|i| finite(first.values.get(i)).unwrap_or(0.0).max(0.0))
            .collect();
        let most = values.iter().copied().fold(0.0, f32::max).max(1e-6);
        // Shares are of the first stage: what reaches each.
        chart.total = values.first().copied().unwrap_or(0.0);
        let big = w.min(d) / 2.0 * 0.9;
        let step = h / n.max(1) as f32;
        chart.bars.set_geometry(&crate::CylinderGeometry::new(
            0.5,
            0.5,
            1.0,
            48,
            1,
            false,
            0.0,
            std::f32::consts::TAU,
        ));
        let (mut pos, mut scale, mut colors) = (vec![], vec![], vec![]);
        for (i, v) in values.iter().enumerate() {
            let r = (big * v / most).max(0.05);
            let y = h - (i as f32 + 0.5) * step;
            pos.push([0.0, y as f64, 0.0]);
            scale.push([2.0 * r, step * 0.86, 2.0 * r]);
            let (l, dk) = PALETTE[i % PALETTE.len()];
            colors.push(rgba(if style.dark { dk } else { l }));
            chart.rows.push(Row {
                series: 0,
                index: i,
            });
            let share = if chart.total > 0.0 {
                v / chart.total * 100.0
            } else {
                0.0
            };
            let text = format!(
                "{}  {} · {share:.0}%",
                chart.categories[i],
                value_label(*v, &style.unit)
            );
            self.label([big + 0.4, y, 0.0], text, LabelAnchor::Right);
        }
        chart.bars.set_positions(&pos);
        chart.bars.set_scales(&scale);
        chart.bars.set_colors(&colors);
        chart.colors = colors;
    }

    /// The first series as tiles on the floor, each raised by its value.
    fn treemap(&mut self, chart: &mut Chart3d, style: &Chart3dStyle) {
        let [w, h, d] = chart.size;
        let first = chart
            .series
            .first()
            .cloned()
            .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
        let values: Vec<f32> = (0..chart.categories.len().max(first.values.len()))
            .map(|i| {
                finite(first.values.get(i))
                    .filter(|v| *v > 0.0)
                    .unwrap_or(0.0)
            })
            .collect();
        chart.categories.resize(values.len(), String::new());
        let most = values.iter().copied().fold(0.0, f32::max).max(1e-6);
        chart.total = values.iter().sum();
        let ramp = style
            .ramp
            .clone()
            .or_else(|| ColorRamp::named("blues"))
            .expect("blues is a named ramp");
        // (ground `[x, y]` is world `(x, -y)`)
        let tiles = crate::math::squarify(&values, [-w / 2.0, -d / 2.0, w, d]);
        let (mut features, mut heights, mut colors) = (vec![], vec![], vec![]);
        let gap = 0.05;
        for (i, t) in tiles.iter().enumerate() {
            if values[i] <= 0.0 || t[2] <= gap * 2.0 || t[3] <= gap * 2.0 {
                continue;
            }
            let (x0, y0, x1, y1) = (t[0] + gap, t[1] + gap, t[0] + t[2] - gap, t[1] + t[3] - gap);
            // (the first rows, the largest, at the back: ground `y` is
            // world `-z`, so the layout's top is the far side)
            let f = |x: f32, y: f32| [x as f64, -y as f64];
            features.push(PolygonFeature::new(vec![
                f(x0, y0),
                f(x1, y0),
                f(x1, y1),
                f(x0, y1),
            ]));
            let tall = (h * 0.6 * values[i] / most).max(0.05);
            heights.push(tall);
            colors.push(bytes(ramp.at(0.25 + 0.75 * values[i] / most)));
            chart.rows.push(Row {
                series: 0,
                index: i,
            });
            // Its name on top, where there is room.
            if t[2] > 1.4 && t[3] > 0.8 {
                let c = [t[0] + t[2] / 2.0, tall + 0.05, t[1] + t[3] / 2.0];
                self.label(c, chart.categories[i].clone(), LabelAnchor::Center);
            }
        }
        chart.slices.set_polygons(&features, 0.0);
        chart.slices.set_elevations(&heights);
        chart.slices.set_colors(&colors);
        chart.colors = colors;
    }

    /// The floor's edges, without walls.
    fn floor_edges(&mut self, chart: &Chart3d) {
        let [w, _, d] = chart.size;
        let (x0, x1, z0, z1) = (-w / 2.0, w / 2.0, -d / 2.0, d / 2.0);
        let axis = chart.ink.axis;
        for (a, b) in [
            ([x0, 0.0, z0], [x1, 0.0, z0]),
            ([x1, 0.0, z0], [x1, 0.0, z1]),
            ([x1, 0.0, z1], [x0, 0.0, z1]),
            ([x0, 0.0, z1], [x0, 0.0, z0]),
        ] {
            self.line(a, b, axis);
        }
    }

    /// The first series' samples as density ridges, a row each going back
    /// (the first at the back), sliced into touching bars so each can be
    /// picked, a line along each top.
    fn ridges(&mut self, chart: &mut Chart3d) {
        let [w, h, d] = chart.size;
        let (x0, x1, z0, z1) = (-w / 2.0, w / 2.0, -d / 2.0, d / 2.0);
        let first = chart
            .series
            .first()
            .cloned()
            .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
        let sets: Vec<Vec<f32>> = first
            .samples
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|s| sorted(s))
            .collect();
        let n = chart.categories.len().max(sets.len());
        chart.categories.resize(n, String::new());
        let set = |i: usize| sets.get(i).map_or(&[][..], |s| &s[..]);
        let bws: Vec<f32> = (0..n).map(|i| crate::math::silverman(set(i))).collect();
        // The axis past each set's ends by two bandwidths.
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (i, &bw) in bws.iter().enumerate().take(n) {
            if let (Some(a), Some(b)) = (set(i).first(), set(i).last()) {
                (lo, hi) = (lo.min(a - 2.0 * bw), hi.max(b + 2.0 * bw));
            }
        }
        if !lo.is_finite() {
            (lo, hi) = (0.0, 1.0);
        }
        let sx = ScaleLinear::new([lo, hi], [x0, x1]).nice(6);
        let [d0, d1] = sx.domain();
        self.floor_edges(chart);
        let tx = sx.ticks(6);
        for (t, text) in tx.iter().zip(tick_texts(&tx)) {
            let at = sx.get(*t);
            self.line([at, 0.0, z0], [at, 0.0, z1], chart.ink.grid);
            self.label([at, 0.0, z1 + 0.3], text, LabelAnchor::Below);
        }
        const STEPS: usize = 56;
        let curves: Vec<Option<(Vec<f32>, Vec<f32>)>> = (0..n)
            .map(|i| {
                let s = set(i);
                let (a, b) = (*s.first()?, *s.last()?);
                let (a, b) = ((a - 2.0 * bws[i]).max(d0), (b + 2.0 * bws[i]).min(d1));
                let at: Vec<f32> = (0..=STEPS)
                    .map(|j| a + (b - a) * j as f32 / STEPS as f32)
                    .collect();
                let dd = crate::math::kde(s, bws[i], &at);
                Some((at, dd))
            })
            .collect();
        let most = curves
            .iter()
            .flatten()
            .flat_map(|c| c.1.iter().copied())
            .fold(0.0f32, f32::max)
            .max(1e-12);
        let rise = |v: f32| v / most * h * 0.7;
        let rows = ScaleBand::new(n, [z0, z1]).padding(0.15);
        let deep = rows.bandwidth().min(0.45);
        let paint = self.paints.first().copied().unwrap_or([128, 128, 128, 255]);
        let mut edge = chart.ink.ground;
        edge[3] = 220;
        let (mut pos, mut scale, mut colors) = (vec![], vec![], vec![]);
        let (mut paths, mut path_colors) = (vec![], vec![]);
        for i in 0..n {
            let z = rows.get(i) + rows.bandwidth() / 2.0;
            if !chart.categories[i].is_empty() {
                self.label(
                    [x1 + 0.3, 0.0, z],
                    chart.categories[i].clone(),
                    LabelAnchor::Right,
                );
            }
            let Some((xs, dd)) = &curves[i] else { continue };
            // A bar per step, its height the density at its middle.
            for j in 0..STEPS {
                let tall = rise((dd[j] + dd[j + 1]) / 2.0);
                if tall < 0.01 {
                    continue;
                }
                let (a, b) = (sx.get(xs[j]), sx.get(xs[j + 1]));
                pos.push([((a + b) / 2.0) as f64, (tall / 2.0) as f64, z as f64]);
                scale.push([(b - a).abs() + 0.002, tall, deep]);
                colors.push(paint);
                chart.rows.push(Row {
                    series: 0,
                    index: i,
                });
            }
            // Its top along the front, and the median up from the floor.
            let front = (z + deep / 2.0 + 0.004) as f64;
            paths.push(
                xs.iter()
                    .zip(dd)
                    .map(|(x, v)| [sx.get(*x) as f64, rise(*v) as f64, front])
                    .collect::<Vec<_>>(),
            );
            path_colors.push(edge);
            if let Some((_, med, _, _)) = spread(set(i)) {
                let dm = crate::math::kde(set(i), bws[i], &[med])[0];
                let xm = sx.get(med) as f64;
                paths.push(vec![[xm, 0.0, front], [xm, rise(dm) as f64, front]]);
                path_colors.push(edge);
            }
        }
        chart.bars.set_positions(&pos);
        chart.bars.set_scales(&scale);
        chart.bars.set_colors(&colors);
        chart.colors = colors;
        chart.lines.set_paths(&paths);
        chart.lines.set_path_colors(&path_colors);
        chart.lines.set_path_widths(&vec![1.5; paths.len()]);
    }

    /// Each series' candles along its row: a body from open to close, a
    /// wick from low to high above and below it.
    fn candles(&mut self, chart: &mut Chart3d, style: &Chart3dStyle) {
        let [w, _, d] = chart.size;
        let (x0, z0) = (-w / 2.0, -d / 2.0);
        let series = chart.series.clone();
        let m = series.len().max(1);
        let candle = |k: usize, i: usize| {
            series[k]
                .ohlc
                .as_ref()
                .and_then(|o| o.get(i))
                .copied()
                .filter(|p| p.iter().all(|v| v.is_finite()))
        };
        let n = chart.categories.len().max(
            series
                .iter()
                .map(|s| s.ohlc.as_ref().map_or(0, |o| o.len()))
                .max()
                .unwrap_or(0),
        );
        chart.categories.resize(n, String::new());
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for k in 0..series.len() {
            for p in (0..n).filter_map(|i| candle(k, i)) {
                (lo, hi) = (lo.min(p[1].min(p[2])), hi.max(p[1].max(p[2])));
            }
        }
        if !lo.is_finite() {
            (lo, hi) = (0.0, 1.0);
        }
        if hi - lo < 1e-6 {
            (lo, hi) = (lo - 1.0, hi + 1.0);
        }
        let y = ScaleLinear::new([lo, hi], [0.0, chart.size[1]]).nice(style.ticks);
        self.walls(chart, &y, style.ticks);
        let bands = ScaleBand::new(n, [x0, x0 + w]).padding(0.3);
        let rows = ScaleBand::new(m, [z0, z0 + d]).padding(0.3);
        let every = (n as f32 / (w / 1.1)).ceil().max(1.0) as usize;
        for i in (0..n).step_by(every) {
            let c = chart.categories[i].clone();
            if !c.is_empty() {
                self.label(
                    [bands.get(i) + bands.bandwidth() / 2.0, 0.0, d / 2.0 + 0.35],
                    c,
                    LabelAnchor::Below,
                );
            }
        }
        let (rise, fall) = (
            {
                let (l, dk) = PALETTE[0];
                rgba(if style.dark { dk } else { l })
            },
            {
                let (l, dk) = PALETTE[7];
                rgba(if style.dark { dk } else { l })
            },
        );
        let thick = bands.bandwidth().min(0.8);
        let deep = rows.bandwidth().min(thick * 1.4);
        let (mut pos, mut scale, mut colors) = (vec![], vec![], vec![]);
        let (mut from, mut to, mut wick) = (vec![], vec![], vec![]);
        for (k, s) in series.iter().enumerate() {
            let z = rows.get(k) + rows.bandwidth() / 2.0;
            if series.len() > 1 {
                self.label([w / 2.0 + 0.3, 0.0, z], s.name.clone(), LabelAnchor::Right);
            }
            for i in 0..n {
                let Some([o, hh, l, c]) = candle(k, i) else {
                    continue;
                };
                let x = bands.get(i) + bands.bandwidth() / 2.0;
                let paint = if c >= o { rise } else { fall };
                let (yo, yc) = (y.get(o), y.get(c));
                let (bottom, top) = (yo.min(yc), yo.max(yc));
                pos.push([x as f64, ((bottom + top) / 2.0) as f64, z as f64]);
                scale.push([thick, (top - bottom).max(0.02), deep]);
                colors.push(paint);
                chart.rows.push(Row {
                    series: k,
                    index: i,
                });
                // (the wick in two, so none of it shows through the body)
                let (yl, yh) = (y.get(l.min(hh)), y.get(l.max(hh)));
                for (a, b) in [(yl, bottom), (top, yh)] {
                    if b - a > 0.005 {
                        from.push([x as f64, a as f64, z as f64]);
                        to.push([x as f64, b as f64, z as f64]);
                        wick.push(paint);
                    }
                }
            }
        }
        chart.bars.set_positions(&pos);
        chart.bars.set_scales(&scale);
        chart.bars.set_colors(&colors);
        chart.colors = colors;
        chart.lines.set_segments(&from, &to);
        chart.lines.set_widths(&vec![2.0; from.len()]);
        chart.lines.set_colors(&wick);
    }

    /// The first series as an extruded ring, a label by each slice.
    fn donut(&mut self, chart: &mut Chart3d, style: &Chart3dStyle) {
        let [w, h, d] = chart.size;
        let first = chart
            .series
            .first()
            .cloned()
            .unwrap_or_else(|| Series3d::new("", Vec::<f32>::new()));
        let mut parts: Vec<(String, f32)> = chart
            .categories
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    c.clone(),
                    finite(first.values.get(i))
                        .filter(|v| *v > 0.0)
                        .unwrap_or(0.0),
                )
            })
            .collect();
        let mut other = false;
        if parts.len() > 8 {
            let mut by: Vec<usize> = (0..parts.len()).collect();
            by.sort_by(|&a, &b| parts[b].1.total_cmp(&parts[a].1));
            let mut keep = by[..7].to_vec();
            keep.sort();
            let rest: f32 = by[7..].iter().map(|&i| parts[i].1).sum();
            parts = keep.iter().map(|&i| parts[i].clone()).collect();
            parts.push((style.other.clone(), rest));
            other = true;
        }
        // What the chart now says: the slices, as one series.
        chart.categories = parts.iter().map(|p| p.0.clone()).collect();
        chart.series = vec![Series3d::new(
            first.name.clone(),
            parts.iter().map(|p| p.1).collect::<Vec<_>>(),
        )];
        let total: f32 = parts.iter().map(|p| p.1).sum();
        chart.total = total;
        let big = w.min(d) / 2.0 * 0.85;
        let r = big * style.hole.clamp(0.0, 0.9);
        let tall = (h * 0.14).max(0.2);
        let tau = std::f32::consts::TAU;
        // (ground `[x, y]` is world `(x, -y)`: `y` runs back)
        let at = |rad: f32, a: f32| {
            [
                (rad * (a * tau).sin()) as f64,
                (rad * (a * tau).cos()) as f64,
            ]
        };
        let pad = 0.06 / big / tau;
        let (mut features, mut colors) = (vec![], vec![]);
        let mut from = 0.0;
        for (i, (name, v)) in parts.iter().enumerate() {
            let to = if total > 0.0 { from + v / total } else { from };
            if to - from > pad * 2.0 {
                let (a0, a1) = (from + pad, to - pad);
                let steps = (((a1 - a0) * 96.0).ceil() as usize).max(2);
                let mut ring: Vec<[f64; 2]> = (0..=steps)
                    .map(|s| at(big, a0 + (a1 - a0) * s as f32 / steps as f32))
                    .collect();
                if r > 1e-3 {
                    ring.extend(
                        (0..=steps)
                            .rev()
                            .map(|s| at(r, a0 + (a1 - a0) * s as f32 / steps as f32)),
                    );
                } else {
                    // A pie's slice closes at the middle.
                    ring.push([0.0, 0.0]);
                }
                features.push(PolygonFeature::new(ring));
                let c = if other && i == parts.len() - 1 {
                    chart.ink.axis
                } else {
                    let (l, dk) = PALETTE[i % PALETTE.len()];
                    rgba(if style.dark { dk } else { l })
                };
                colors.push(c);
                chart.rows.push(Row {
                    series: 0,
                    index: i,
                });
                // Its name and share outside it, at its middle.
                let mid = (from + to) / 2.0;
                let p = at(big * 1.16, mid);
                let share = v / total.max(1e-6) * 100.0;
                let anchor = if p[0] >= 0.0 {
                    LabelAnchor::Right
                } else {
                    LabelAnchor::Left
                };
                self.label(
                    [p[0] as f32, tall * 0.5, -p[1] as f32],
                    format!("{name} {share:.0}%"),
                    anchor,
                );
            }
            from = to;
        }
        chart.slices.set_polygons(&features, 0.0);
        chart.slices.set_elevations(&vec![tall; features.len()]);
        chart.slices.set_colors(&colors);
        chart.colors = colors;
        // The total in the hole; a pie has none.
        if r > 1e-3 {
            self.label(
                [0.0, tall + 0.05, 0.0],
                value_label(total, &style.unit),
                LabelAnchor::Center,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> CaptionFont {
        CaptionFont::builtin()
    }

    #[test]
    fn bars_stand_in_rows_and_say_what_they_are() {
        let style = Chart3dStyle::default();
        let c = Chart3d::new(
            &["Q1", "Q2"],
            &[
                Series3d::new("North", [3.0, 4.0]),
                Series3d::new("South", [2.0, f32::NAN]),
            ],
            &style,
            font(),
        );
        assert_eq!(c.bars.instance_count(), 3);
        assert_eq!(c.describe(0).as_deref(), Some("Q1 · North: 3"));
        assert_eq!(c.describe(2).as_deref(), Some("Q1 · South: 2"));
        assert_eq!(c.describe(3), None);
    }

    #[test]
    fn a_stack_goes_up_and_down_and_a_donut_folds() {
        let style = Chart3dStyle {
            kind: Chart3dKind::StackedBars,
            ..Default::default()
        };
        let mut c = Chart3d::new(
            &["Jan"],
            &[
                Series3d::new("Sales", [4.0]),
                Series3d::new("Costs", [-3.0]),
            ],
            &style,
            font(),
        );
        assert_eq!(c.bars.instance_count(), 2);
        c.highlight(Some(1));
        assert_eq!(c.describe(1).as_deref(), Some("Jan · Costs: −3"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Donut,
            ..Default::default()
        };
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let c = Chart3d::new(
            &names,
            &[Series3d::new(
                "Parts",
                [50.0, 1.0, 40.0, 30.0, 20.0, 2.0, 10.0, 15.0, 3.0, 29.0],
            )],
            &style,
            font(),
        );
        assert_eq!(c.slices.feature_count(), 8);
        assert_eq!(c.describe(0).as_deref(), Some("a: 50 · 25%"));
        assert_eq!(c.describe(7).as_deref(), Some("Other: 6 · 3%"));
    }

    #[test]
    fn waterfalls_float_and_histograms_bin() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Waterfall,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["In", "Out"],
            &[Series3d::new("Δ", [10.0, -4.0])],
            &style,
            font(),
        );
        assert_eq!(c.bars.instance_count(), 3, "two changes and the total");
        assert_eq!(c.describe(1).as_deref(), Some("Out: −4 → 6"));
        assert_eq!(c.describe(2).as_deref(), Some("Total: 6"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Histogram,
            ..Default::default()
        };
        let values: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let c = Chart3d::new(&[], &[Series3d::new("v", values)], &style, font());
        assert_eq!(c.bars.instance_count(), 8);
        assert_eq!(c.describe(7).as_deref(), Some("14–16: 2"));
    }

    #[test]
    fn lollipops_and_a_funnel() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Lollipop,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["a", "b"],
            &[Series3d::new("v", [2.0, 3.0])],
            &style,
            font(),
        );
        assert_eq!(
            (c.points.instance_count(), c.lines.instance_count()),
            (2, 2)
        );
        assert_eq!(c.describe(1).as_deref(), Some("b: 3"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Funnel,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["Visit", "Cart", "Paid"],
            &[Series3d::new("n", [1000.0, 400.0, 100.0])],
            &style,
            font(),
        );
        assert_eq!(c.bars.instance_count(), 3);
        assert_eq!(c.describe(2).as_deref(), Some("Paid: 100 · 10%"));
    }

    #[test]
    fn a_rose_stacks_wedges_and_a_calendar_rows_weekdays() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Rose,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["Jan", "Feb"],
            &[
                Series3d::new("Wounds", [2.0, 1.0]),
                Series3d::new("Disease", [5.0, 0.0]),
            ],
            &style,
            font(),
        );
        assert_eq!(c.slices.feature_count(), 3, "none for nothing");
        assert_eq!(c.describe(1).as_deref(), Some("Jan · Disease: 5"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Calendar,
            first_weekday: 2,
            ..Default::default()
        };
        // From a Wednesday: nine days are two weeks.
        let days: Vec<f32> = (1..=9).map(|d| d as f32).collect();
        let c = Chart3d::new(&[], &[Series3d::new("Commits", days)], &style, font());
        assert_eq!(c.bars.instance_count(), 9);
        assert_eq!(c.describe(0).as_deref(), Some("W2 · Mon: 6"));
    }

    #[test]
    fn treemap_tiles_and_a_pie() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Treemap,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["a", "b", "c"],
            &[Series3d::new("v", [6.0, 0.0, 2.0])],
            &style,
            font(),
        );
        assert_eq!(c.slices.feature_count(), 2, "nothing has no tile");
        assert_eq!(c.describe(1).as_deref(), Some("c: 2 · 25%"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Donut,
            hole: 0.0,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["a", "b"],
            &[Series3d::new("v", [1.0, 3.0])],
            &style,
            font(),
        );
        assert_eq!(c.slices.feature_count(), 2);
    }

    #[test]
    fn ridges_are_rows_of_slices_and_candles_split_their_wicks() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Ridgeline,
            ..Default::default()
        };
        let mut c = Chart3d::new(
            &["a", "b"],
            &[Series3d::samples(
                "t",
                vec![vec![1.0, 2.0, 2.5, 3.0, 9.0], vec![]],
            )],
            &style,
            font(),
        );
        let slices = c.bars.instance_count();
        assert!(slices > 20, "{slices}");
        assert_eq!(
            c.describe(0).as_deref(),
            Some("a: Median 2.5 · 2 – 3 · n 5")
        );
        assert_eq!(
            c.describe(slices - 1).as_deref(),
            Some("a: Median 2.5 · 2 – 3 · n 5")
        );
        c.highlight(Some(3));
        let style = Chart3dStyle {
            kind: Chart3dKind::Candlestick,
            ..Default::default()
        };
        let c = Chart3d::new(
            &["Mon", "Tue"],
            &[Series3d::ohlc(
                "X",
                &[(10.0, 12.0, 9.0, 11.0), (11.0, 11.0, 8.0, 8.5)],
            )],
            &style,
            font(),
        );
        assert_eq!(c.bars.instance_count(), 2);
        // Above and below the first body; only below the second's.
        assert_eq!(c.lines.instance_count(), 3);
        assert_eq!(
            c.describe(1).as_deref(),
            Some("Tue: Open 11, High 11, Low 8, Close 8.5")
        );
    }

    #[test]
    fn scatter_points_and_a_surface_mesh() {
        let style = Chart3dStyle {
            kind: Chart3dKind::Scatter,
            ..Default::default()
        };
        let c = Chart3d::new(
            &[],
            &[Series3d::points("A", &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]])],
            &style,
            font(),
        );
        assert_eq!(c.points.instance_count(), 2);
        assert_eq!(c.describe(1).as_deref(), Some("A: 4, 5, 6"));
        let style = Chart3dStyle {
            kind: Chart3dKind::Surface,
            ..Default::default()
        };
        let mut c = Chart3d::new(
            &["a", "b", "c"],
            &[
                Series3d::new("r1", [1.0, 2.0, 3.0]),
                Series3d::new("r2", [2.0, 3.0, 4.0]),
            ],
            &style,
            font(),
        );
        assert!(c.surface.is_some(), "a mesh for the scene");
        let mut scene = Scene::new();
        c.add_to(&mut scene);
        assert!(c.surface.is_none(), "given to it");
    }
}
