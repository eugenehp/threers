//! Every kind of `marks::chart3d`, on one sheet: bars in rows by region,
//! a cash flow stacked up and down, a line per platform, three clusters in
//! a box of axes, a surface over a grid, a budget's donut, countries as
//! bubbles, a profit bridge as a waterfall, response times binned, disk use
//! as a treemap, browser share as a pie, and a year of months as columns
//! coloured by value, lollipops, a checkout funnel, bars on a light
//! ground, Nightingale's rose, and a year of commits as a calendar. The bars'
//! panel picks one bar on the GPU, raises it and says what it is. Written
//! to `out/charts_3d.png`.
//!
//! ```bash
//! cargo run --release --features captions --example charts_3d
//! ```

use threers::captions::CaptionFont;
use threers::marks::chart3d::{Chart3d, Chart3dKind, Chart3dStyle, Series3d};
use threers::marks::{LabelAnchor, MarkView, Origin, TextLabel, TextLabels};
use threers::math::ColorRamp;
use threers::prelude::*;

const W: u32 = 480;
const H: u32 = 360;

fn font() -> CaptionFont {
    [
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok())
    .and_then(|b| CaptionFont::from_ttf_bytes(&b).ok())
    .unwrap_or_else(CaptionFont::builtin)
}

/// A deterministic hash in `[0, 1)`, for data that looks measured.
fn noise(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    (x & 0xff_ffff) as f32 / 16_777_216.0
}

/// One panel: the chart over a lit floor, its title in the corner; `pick`
/// a pixel to raise and describe what is under it.
fn panel(title: &str, chart: Chart3d, pick: Option<(f32, f32)>) -> Vec<u8> {
    panel_on(title, chart, pick, 0x10131a, [236, 240, 248, 255])
}

/// [`panel`] on a ground of `ground`, its title in `ink`.
fn panel_on(
    title: &str,
    mut chart: Chart3d,
    pick: Option<(f32, f32)>,
    ground: u32,
    ink: [u8; 4],
) -> Vec<u8> {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(ground);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.7));
    let mut sun = DirectionalLight::new(Color::WHITE, 1.5);
    sun.direction = Vector3::new(-0.4, -1.0, -0.6).normalize();
    scene.add_light(sun);
    chart.add_to(&mut scene);
    let camera = chart.camera(W as f32 / H as f32);
    let view = MarkView::new(&camera, Origin::new(0.0, 0.0, 0.0), (W, H));
    chart.place(&view);

    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .build()
        .expect("a GPU adapter");
    hr.render(&mut scene, &camera);
    let mut marks = hr.mark_renderer();
    let mut said = title.to_string();
    if let Some((x, y)) = pick {
        let hit = hr.pick_marks(&mut marks, &view, &mut [chart.data()], (x, y), 4);
        if let Some(i) = hit.map(|h| h.index as usize) {
            chart.highlight(Some(i));
            if let Some(d) = chart.describe(i) {
                println!("  picked {i}: {d}");
                said = format!("{title} — {d}");
            }
        }
    }
    // The title, top left: a label pinned to the near plane's corner.
    let mut heading = TextLabels::new(font());
    heading.font_size = 14.0;
    let corner = camera_corner(&camera);
    let mut l = TextLabel::new(corner, said);
    l.anchor = LabelAnchor::BelowRight;
    l.color = ink;
    heading.set_labels(vec![l]);
    heading.place(&view);
    let mut layers = chart.layers();
    layers.push(&mut heading);
    hr.draw_marks(&mut marks, &view, &mut layers[..]);
    hr.read_rgba()
}

/// A point just inside the top-left corner of what `camera` sees.
fn camera_corner(camera: &PerspectiveCamera) -> [f64; 3] {
    let p =
        Vector3::new(-0.93, 0.9, 0.2).unproject(&camera.view_matrix(), &camera.projection_matrix());
    [p.x as f64, p.y as f64, p.z as f64]
}

fn main() {
    let quarters = ["Q1", "Q2", "Q3", "Q4"];
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun"];
    let style = |kind| Chart3dStyle {
        kind,
        label_size: 12.0,
        ..Default::default()
    };

    let bars = Chart3d::new(
        &quarters,
        &[
            Series3d::new("North", [3.1, 3.6, 4.2, 4.8]),
            Series3d::new("South", [2.4, 2.2, 2.9, 3.5]),
            Series3d::new("West", [1.2, 1.9, 2.4, 2.6]),
        ],
        &Chart3dStyle {
            unit: "M".into(),
            ..style(Chart3dKind::Bars)
        },
        font(),
    );
    let stacked = Chart3d::new(
        &months,
        &[
            Series3d::new("Sales", [42.0, 38.0, 51.0, 47.0, 55.0, 61.0]),
            Series3d::new("Services", [12.0, 15.0, 14.0, 18.0, 17.0, 21.0]),
            Series3d::new("Costs", [-30.0, -41.0, -35.0, -38.0, -44.0, -40.0]),
        ],
        &style(Chart3dKind::StackedBars),
        font(),
    );
    let lines = Chart3d::new(
        &months,
        &[
            Series3d::new(
                "Web",
                [12_400.0, 15_100.0, 14_200.0, 18_900.0, 21_300.0, 24_800.0],
            ),
            Series3d::new(
                "iOS",
                [8_200.0, 9_000.0, 11_800.0, 12_100.0, 14_900.0, 15_600.0],
            ),
            Series3d::new(
                "Android",
                [5_100.0, 6_300.0, 6_000.0, 8_800.0, 9_400.0, 11_200.0],
            ),
        ],
        &style(Chart3dKind::Lines),
        font(),
    );
    let clusters: Vec<Series3d> = [(2.0f32, 3.0f32, 7.0f32), (6.0, 6.0, 3.0), (7.5, 2.0, 8.0)]
        .iter()
        .enumerate()
        .map(|(c, &(cx, cy, cz))| {
            let pts: Vec<[f32; 3]> = (0..120u32)
                .map(|i| {
                    let j = c as u32 * 1000 + i * 3;
                    let g = |k: u32| (noise(j + k) + noise(j + k + 500) - 1.0) * 1.6;
                    [cx + g(0), cy + g(1), cz + g(2)]
                })
                .collect();
            Series3d::points(format!("Cluster {}", c + 1), &pts)
        })
        .collect();
    let scatter = Chart3d::new(&[], &clusters, &style(Chart3dKind::Scatter), font());
    let cols: Vec<String> = (0..24).map(|i| format!("{i}")).collect();
    let cols: Vec<&str> = cols.iter().map(|c| c.as_str()).collect();
    let rows: Vec<Series3d> = (0..16)
        .map(|k| {
            let v: Vec<f32> = (0..24)
                .map(|i| {
                    let (x, z) = (i as f32 / 23.0 * 6.0 - 3.0, k as f32 / 15.0 * 6.0 - 3.0);
                    (x * 1.1).sin() * (z * 0.9).cos() * 2.0 + (-(x * x + z * z) / 4.0).exp() * 3.0
                })
                .collect();
            Series3d::new(format!("{k}"), v)
        })
        .collect();
    let surface = Chart3d::new(
        &cols,
        &rows,
        &Chart3dStyle {
            ramp: ColorRamp::named("viridis"),
            ..style(Chart3dKind::Surface)
        },
        font(),
    );
    let donut = Chart3d::new(
        &[
            "Housing",
            "Food",
            "Transport",
            "Savings",
            "Leisure",
            "Bills",
            "Gifts",
            "Books",
            "Pets",
        ],
        &[Series3d::new(
            "Budget",
            [1450.0, 620.0, 310.0, 500.0, 280.0, 190.0, 60.0, 45.0, 90.0],
        )],
        &style(Chart3dKind::Donut),
        font(),
    );

    let countries = Chart3d::new(
        &[],
        &[
            Series3d::bubbles(
                "Asia",
                &[
                    [4.0, 71.0, 2.0, 1400.0],
                    [12.0, 77.0, 4.0, 120.0],
                    [2.5, 69.0, 1.5, 270.0],
                    [40.0, 84.0, 6.0, 125.0],
                ],
            ),
            Series3d::bubbles(
                "Europe",
                &[
                    [45.0, 81.0, 7.5, 83.0],
                    [38.0, 82.0, 7.0, 67.0],
                    [30.0, 83.0, 6.5, 47.0],
                    [14.0, 75.0, 3.0, 38.0],
                ],
            ),
            Series3d::bubbles(
                "Africa",
                &[
                    [2.0, 63.0, 0.8, 220.0],
                    [6.0, 64.0, 1.2, 60.0],
                    [1.2, 66.0, 0.5, 120.0],
                ],
            ),
        ],
        &style(Chart3dKind::Scatter),
        font(),
    );
    let bridge = Chart3d::new(
        &["Revenue", "Costs", "Tax", "Grants", "Refunds"],
        &[Series3d::new("Change", [420.0, -260.0, -48.0, 35.0, -22.0])],
        &style(Chart3dKind::Waterfall),
        font(),
    );
    let times: Vec<f32> = (0..400u32)
        .map(|i| {
            120.0
                + 60.0 * (noise(i * 3) + noise(i * 3 + 1) + noise(i * 3 + 2) - 1.5)
                + if i % 23 == 0 { 140.0 } else { 0.0 }
        })
        .collect();
    let binned = Chart3d::new(
        &[],
        &[Series3d::new("Requests", times)],
        &style(Chart3dKind::Histogram),
        font(),
    );

    let disk = Chart3d::new(
        &[
            "Photos", "Videos", "Apps", "Music", "Mail", "Docs", "System", "Games", "Cache",
            "Other",
        ],
        &[Series3d::new(
            "GB",
            [182.0, 140.0, 64.0, 38.0, 22.0, 18.0, 30.0, 52.0, 9.0, 6.0],
        )],
        &style(Chart3dKind::Treemap),
        font(),
    );
    let pie = Chart3d::new(
        &["Chrome", "Safari", "Edge", "Firefox", "Other"],
        &[Series3d::new("Share", [65.0, 18.0, 5.0, 3.0, 9.0])],
        &Chart3dStyle {
            hole: 0.0,
            unit: "%".into(),
            ..style(Chart3dKind::Donut)
        },
        font(),
    );
    let years: Vec<Series3d> = (0..5)
        .map(|y| {
            let v: Vec<f32> = (0..12)
                .map(|m| {
                    2.0 + 0.35 * y as f32
                        + 1.2 * ((m as f32 - 3.0) / 12.0 * std::f32::consts::TAU).sin()
                        + 0.5 * noise(y * 12 + m)
                })
                .collect();
            Series3d::new(format!("{}", 2021 + y), v)
        })
        .collect();
    let months12 = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let heat = Chart3d::new(
        &months12,
        &years,
        &Chart3dStyle {
            ramp: ColorRamp::named("viridis"),
            ..style(Chart3dKind::Bars)
        },
        font(),
    );

    let lollipops = Chart3d::new(
        &quarters,
        &[
            Series3d::new("North", [3.1, 3.6, 4.2, 4.8]),
            Series3d::new("South", [2.4, 2.2, 2.9, 3.5]),
            Series3d::new("West", [1.2, 1.9, 2.4, 2.6]),
        ],
        &style(Chart3dKind::Lollipop),
        font(),
    );
    let funnel = Chart3d::new(
        &["Visited", "Viewed", "Cart", "Checkout", "Paid"],
        &[Series3d::new(
            "People",
            [12_400.0, 7_900.0, 3_100.0, 1_450.0, 1_210.0],
        )],
        &style(Chart3dKind::Funnel),
        font(),
    );
    let light = Chart3d::new(
        &quarters,
        &[
            Series3d::new("North", [3.1, 3.6, 4.2, 4.8]),
            Series3d::new("South", [2.4, 2.2, 2.9, 3.5]),
        ],
        &Chart3dStyle {
            dark: false,
            ..style(Chart3dKind::Bars)
        },
        font(),
    );

    let rose = Chart3d::new(
        &[
            "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Jan", "Feb", "Mar",
        ],
        &[
            Series3d::new(
                "Wounds",
                [
                    0.0, 0.0, 0.0, 0.0, 1.0, 81.0, 132.0, 287.0, 114.0, 83.0, 42.0, 32.0,
                ],
            ),
            Series3d::new(
                "Other",
                [
                    5.0, 9.0, 6.0, 23.0, 30.0, 70.0, 128.0, 106.0, 131.0, 324.0, 361.0, 172.0,
                ],
            ),
            Series3d::new(
                "Disease",
                [
                    1.0, 12.0, 11.0, 359.0, 828.0, 788.0, 503.0, 844.0, 1725.0, 2761.0, 2120.0,
                    1205.0,
                ],
            ),
        ],
        &style(Chart3dKind::Rose),
        font(),
    );
    let commits: Vec<f32> = (0..182u32)
        .map(|d| {
            let weekend = matches!((d + 2) % 7, 5 | 6);
            let busy = ((d as f32 / 30.0).sin() * 0.5 + 0.5) * if weekend { 1.5 } else { 7.0 };
            (busy * (0.4 + noise(d))).round()
        })
        .collect();
    let calendar = Chart3d::new(
        &[],
        &[Series3d::new("Commits", commits)],
        &Chart3dStyle {
            first_weekday: 2,
            ..style(Chart3dKind::Calendar)
        },
        font(),
    );

    // Daily highs by month: near normal (four hashes summed), one month
    // of two kinds of weather.
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug"];
    let highs: Vec<Vec<f32>> = (0..8u32)
        .map(|m| {
            let mid = 4.0 + 18.0 * ((m as f32 - 0.5) / 12.0 * std::f32::consts::PI).sin();
            (0..31u32)
                .map(|d| {
                    let i = 5000 + m * 64 + d;
                    let z = (noise(i) + noise(i + 7919) + noise(i + 15_000) + noise(i + 23_000)
                        - 2.0)
                        * 1.7;
                    let split = if m == 3 {
                        if d % 2 == 0 {
                            -2.5
                        } else {
                            2.5
                        }
                    } else {
                        0.0
                    };
                    mid + 2.5 * z + split
                })
                .collect()
        })
        .collect();
    let ridges = Chart3d::new(
        &months,
        &[Series3d::samples("Daily high", highs)],
        &Chart3dStyle {
            unit: "°".into(),
            ..style(Chart3dKind::Ridgeline)
        },
        font(),
    );
    // Two shares' prices over twenty days.
    let days: Vec<String> = (1..=20).map(|d| format!("{d}")).collect();
    let days: Vec<&str> = days.iter().map(|d| d.as_str()).collect();
    let tickers: Vec<Series3d> = ["ACME", "Globex"]
        .iter()
        .enumerate()
        .map(|(k, name)| {
            let mut close = 100.0 - 12.0 * k as f32;
            let prices: Vec<(f32, f32, f32, f32)> = (0..20u32)
                .map(|d| {
                    let i = 9000 + k as u32 * 100 + d * 3;
                    let open = close;
                    close = open + (noise(i) - 0.47) * 6.0;
                    (
                        open,
                        open.max(close) + noise(i + 1) * 2.0,
                        open.min(close) - noise(i + 2) * 2.0,
                        close,
                    )
                })
                .collect();
            Series3d::ohlc(*name, &prices)
        })
        .collect();
    let candles = Chart3d::new(&days, &tickers, &style(Chart3dKind::Candlestick), font());

    // Where a pointer would rest on the bars' panel: the front row's third.
    let pick = {
        let c = bars.camera(W as f32 / H as f32);
        let v = MarkView::new(&c, Origin::new(0.0, 0.0, 0.0), (W, H));
        v.project([0.85, 1.0, 2.0]).map(|p| (p[0], p[1]))
    };
    let shots = [
        panel("Revenue by region ($M)", bars, pick),
        panel("Cash flow", stacked, None),
        panel("Visitors by platform", lines, None),
        panel("Three clusters", scatter, None),
        panel("A surface over a grid", surface, None),
        panel("Budget", donut, None),
        panel("Income, life, schooling, population", countries, None),
        panel("Profit bridge ($K)", bridge, None),
        panel("Response times (ms)", binned, None),
        panel("Disk use (GB)", disk, None),
        panel("Browser share", pie, None),
        panel("Five years by month", heat, None),
        panel("Revenue by region, as lollipops", lollipops, None),
        panel("Checkout funnel", funnel, None),
        panel_on(
            "On a light ground",
            light,
            None,
            0xf6f6f4,
            [30, 32, 38, 255],
        ),
        panel("Causes of death, by month", rose, None),
        panel("Commits, half a year", calendar, None),
        panel("Daily high by month (°C)", ridges, None),
        panel("Two shares, twenty days", candles, None),
    ];
    let (w, h) = (W * 3, H * 7);
    let mut sheet = vec![0u8; (w * h * 4) as usize];
    for (k, shot) in shots.iter().enumerate() {
        let (ox, oy) = ((k as u32 % 3) * W, (k as u32 / 3) * H);
        for y in 0..H {
            let at = (((oy + y) * w + ox) * 4) as usize;
            let row = (y * W * 4) as usize..((y + 1) * W * 4) as usize;
            sheet[at..at + (W * 4) as usize].copy_from_slice(&shot[row]);
        }
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/charts_3d.png", encode_png(w, h, &sheet)).unwrap();
    println!("wrote out/charts_3d.png");
}
