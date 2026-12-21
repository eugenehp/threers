//! The kit's charts, light and dark, drawn on the GPU:
//! `cargo run --example ui_charts --features ui -- OUT_DIR`.

use threers::renderer::UiPass;
use threers::ui::charts::{bar_chart, chart, ChartKind, ChartStyle, Curve, Series, StackOffset};
use threers::ui::environment::Token;
use threers::ui::states::Theme;
use threers::ui::{style, NodeId, Ui};

const W: u32 = 1000;
const H: u32 = 5400;

/// Samples about `mid`, `spread` wide, the same each run: Irwin–Hall's
/// sum of four uniforms, near normal. `bimodal` splits them in two.
fn samples(seed: u32, n: usize, mid: f32, spread: f32, bimodal: bool) -> Vec<f32> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    let mut u = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as f32 / u32::MAX as f32
    };
    (0..n)
        .map(|i| {
            let z = (u() + u() + u() + u() - 2.0) * 1.7;
            let off = if bimodal {
                if i % 2 == 0 {
                    -1.2
                } else {
                    1.2
                }
            } else {
                0.0
            };
            mid + spread * (z * if bimodal { 0.5 } else { 1.0 } + off)
        })
        .collect()
}

fn card(ui: &mut Ui, parent: NodeId, title: &str) -> NodeId {
    let c = ui.add_box(
        parent,
        style! { display: flex; flex-direction: column; gap: 10px; padding: 16px; border-radius: 12px; width: 400px; },
    );
    ui.token_style(c, &[("background", Token::Surface)]);
    let t = ui.add_box(c, style! { font-size: 14px; font-weight: 600; });
    ui.add_text(t, title);
    c
}

fn page(ui: &mut Ui, root: NodeId) {
    let page = ui.add_box(
        root,
        style! { display: flex; flex-wrap: wrap; gap: 20px; padding: 24px; width: 1000px; box-sizing: border-box; align-content: flex-start; },
    );
    let c = card(ui, page, "Steps this week (thousands)");
    bar_chart(
        ui,
        c,
        "Steps this week",
        &[
            ("Mon", 4.2),
            ("Tue", 7.9),
            ("Wed", 6.1),
            ("Thu", 9.4),
            ("Fri", 5.3),
            ("Sat", 11.0),
            ("Sun", 3.2),
        ],
        120.0,
    );

    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun"];
    let c = card(ui, page, "Visitors by platform");
    let lines = chart(
        ui,
        c,
        "Visitors by platform",
        &months,
        &[
            Series::new(
                "Web",
                [12_400.0, 15_100.0, 14_200.0, 18_900.0, 21_300.0, 24_800.0],
            ),
            Series::new(
                "iOS",
                [8_200.0, 9_000.0, 11_800.0, 12_100.0, 14_900.0, 15_600.0],
            ),
            Series::new(
                "Android",
                [5_100.0, 6_300.0, 6_000.0, 8_800.0, 9_400.0, 11_200.0],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::Lines,
            width: Some(368.0),
            ..Default::default()
        },
    );
    lines.show(ui, Some(3));

    let c = card(ui, page, "Revenue by region ($M)");
    let grouped = chart(
        ui,
        c,
        "Revenue by region",
        &["Q1", "Q2", "Q3", "Q4"],
        &[
            Series::new("North", [3.1, 3.6, 4.2, 4.8]),
            Series::new("South", [2.4, 2.2, 2.9, 3.5]),
            Series::new("West", [1.2, 1.9, 2.4, 2.6]),
        ],
        &ChartStyle {
            unit: "M".into(),
            ..Default::default()
        },
    );
    grouped.show(ui, Some(2));

    let c = card(ui, page, "Cash flow");
    chart(
        ui,
        c,
        "Cash flow",
        &months,
        &[
            Series::new("Sales", [42.0, 38.0, 51.0, 47.0, 55.0, 61.0]),
            Series::new("Services", [12.0, 15.0, 14.0, 18.0, 17.0, 21.0]),
            Series::new("Costs", [-30.0, -41.0, -35.0, -38.0, -44.0, -40.0]),
        ],
        &ChartStyle {
            kind: ChartKind::StackedBars,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Energy mix (TWh)");
    let mix = chart(
        ui,
        c,
        "Energy mix",
        &["2019", "2020", "2021", "2022", "2023", "2024", "2025"],
        &[
            Series::new("Gas", [42.0, 40.0, 41.0, 37.0, 33.0, 30.0, 27.0]),
            Series::new("Wind", [18.0, 22.0, 24.0, 29.0, 33.0, 37.0, 41.0]),
            Series::new("Solar", [6.0, 8.0, 11.0, 14.0, 18.0, 23.0, 28.0]),
            Series::new("Nuclear", [20.0, 19.0, 19.0, 18.0, 18.0, 17.0, 17.0]),
        ],
        &ChartStyle {
            kind: ChartKind::StackedArea,
            width: Some(368.0),
            ..Default::default()
        },
    );
    mix.show(ui, Some(4));

    let c = card(ui, page, "Most used languages (%)");
    chart(
        ui,
        c,
        "Most used languages",
        &["JavaScript", "Python", "TypeScript", "Java", "C#", "Rust"],
        &[Series::new("Share", [62.3, 51.0, 38.5, 30.3, 27.1, 12.6])],
        &ChartStyle {
            kind: ChartKind::HorizontalBars,
            height: 180.0,
            unit: "%".into(),
            ..Default::default()
        },
    );

    let c = card(ui, page, "Height and weight");
    let pts = |seed: u32, cx: f32, cy: f32| -> Vec<(f32, f32)> {
        (0..40u32)
            .map(|i| {
                let h = |k: u32| {
                    let mut x = (seed * 977 + i * 31 + k).wrapping_mul(0x9e37_79b9);
                    x ^= x >> 15;
                    x = x.wrapping_mul(0x2c1b_3c6d);
                    x ^= x >> 12;
                    (x & 0xffff) as f32 / 65536.0 - 0.5
                };
                let d = h(1) * 24.0;
                (cx + d, cy + d * 0.9 + h(2) * 14.0)
            })
            .collect()
    };
    let scatter = chart(
        ui,
        c,
        "Height and weight",
        &[],
        &[
            Series::points("Group A", &pts(1, 168.0, 64.0)),
            Series::points("Group B", &pts(2, 180.0, 79.0)),
        ],
        &ChartStyle {
            kind: ChartKind::Scatter,
            width: Some(368.0),
            height: 180.0,
            unit: " kg".into(),
            ..Default::default()
        },
    );
    scatter.show(ui, Some(52));

    let c = card(ui, page, "Budget");
    let budget = chart(
        ui,
        c,
        "Budget",
        &[
            "Housing",
            "Food",
            "Transport",
            "Savings",
            "Leisure",
            "Other bills",
            "Gifts",
            "Books",
            "Pets",
            "Plants",
        ],
        &[Series::new(
            "Spend",
            [
                1450.0, 620.0, 310.0, 500.0, 280.0, 190.0, 60.0, 45.0, 90.0, 20.0,
            ],
        )],
        &ChartStyle {
            kind: ChartKind::Donut,
            height: 150.0,
            ..Default::default()
        },
    );
    budget.show(ui, Some(1));

    let c = card(ui, page, "Commits by hour");
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let hours = ["6", "8", "10", "12", "14", "16", "18", "20", "22"];
    let grid: Vec<Series> = days
        .iter()
        .enumerate()
        .map(|(d, name)| {
            let weekend = d >= 5;
            let v: Vec<f32> = (0..hours.len())
                .map(|h| {
                    let peak = (-(h as f32 - 3.5).powi(2) / 6.0).exp();
                    let base = if weekend { 4.0 } else { 18.0 };
                    (base * peak + 3.0 * ((d * 7 + h * 3) % 5) as f32).round()
                })
                .collect();
            Series::new(*name, v)
        })
        .collect();
    let heat = chart(
        ui,
        c,
        "Commits by hour",
        &hours,
        &grid,
        &ChartStyle {
            kind: ChartKind::Heatmap,
            width: Some(368.0),
            height: 180.0,
            ..Default::default()
        },
    );
    heat.show(ui, Some(13));

    let c = card(ui, page, "Response times (ms)");
    let times: Vec<f32> = (0..400u32)
        .map(|i| {
            let u = |k: u32| ((i * 2654435761u32.wrapping_add(k * 97)) >> 8) as f32 / 16_777_216.0;
            120.0 + 60.0 * (u(1) + u(2) + u(3) - 1.5) + if i % 23 == 0 { 140.0 } else { 0.0 }
        })
        .collect();
    let hist = chart(
        ui,
        c,
        "Response times",
        &[],
        &[Series::new("Requests", times.clone())],
        &ChartStyle {
            kind: ChartKind::Histogram,
            width: Some(368.0),
            ..Default::default()
        },
    );
    hist.show(ui, Some(2));

    let c = card(ui, page, "Profit bridge ($K)");
    chart(
        ui,
        c,
        "Profit bridge",
        &["Revenue", "Costs", "Tax", "Grants", "Refunds"],
        &[Series::new("Change", [420.0, -260.0, -48.0, 35.0, -22.0])],
        &ChartStyle {
            kind: ChartKind::Waterfall,
            width: Some(368.0),
            ..Default::default()
        },
    );

    let c = card(ui, page, "Response times by region (ms)");
    let sample = |seed: u32, mid: f32, spread: f32| -> Vec<f32> {
        (0..60u32)
            .map(|i| {
                let u = |k: u32| {
                    ((((seed * 131 + i) * 2654435761u32).wrapping_add(k * 40503)) >> 8) as f32
                        / 16_777_216.0
                };
                mid + spread * (u(1) + u(2) + u(3) - 1.5)
                    + if i % 29 == 0 { spread * 1.6 } else { 0.0 }
            })
            .collect()
    };
    let boxes = chart(
        ui,
        c,
        "Response times by region",
        &["EU", "US", "Asia", "LatAm"],
        &[
            Series::samples(
                "Web",
                vec![
                    sample(1, 110.0, 40.0),
                    sample(2, 95.0, 30.0),
                    sample(3, 160.0, 70.0),
                    sample(4, 140.0, 50.0),
                ],
            ),
            Series::samples(
                "App",
                vec![
                    sample(5, 90.0, 30.0),
                    sample(6, 80.0, 25.0),
                    sample(7, 130.0, 60.0),
                    sample(8, 120.0, 45.0),
                ],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::BoxPlot,
            width: Some(368.0),
            ..Default::default()
        },
    );
    boxes.show(ui, Some(2));

    let c = card(ui, page, "Countries: income and life");
    let bubbles = chart(
        ui,
        c,
        "Income and life expectancy",
        &["A", "B", "C", "D", "E", "F", "G", "H"],
        &[
            Series::bubbles(
                "Asia",
                &[
                    (4.0, 71.0, 1400.0),
                    (12.0, 77.0, 120.0),
                    (2.5, 69.0, 270.0),
                    (40.0, 84.0, 125.0),
                ],
            ),
            Series::bubbles(
                "Europe",
                &[
                    (45.0, 81.0, 83.0),
                    (38.0, 82.0, 67.0),
                    (30.0, 83.0, 47.0),
                    (14.0, 75.0, 38.0),
                ],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::Scatter,
            width: Some(368.0),
            height: 180.0,
            unit: " y".into(),
            ..Default::default()
        },
    );
    bubbles.show(ui, Some(0));

    let c = card(ui, page, "Releases per month");
    chart(
        ui,
        c,
        "Releases per month",
        &["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"],
        &[Series::new(
            "Releases",
            [3.0, 5.0, 4.0, 7.0, 6.0, 9.0, 8.0, 4.0, 6.0, 11.0, 7.0, 5.0],
        )],
        &ChartStyle {
            kind: ChartKind::Lollipop,
            width: Some(368.0),
            ..Default::default()
        },
    );

    let c = card(ui, page, "Life expectancy, 1990 and 2020");
    let gap = chart(
        ui,
        c,
        "Life expectancy",
        &["Ethiopia", "India", "Brazil", "China", "Poland", "Japan"],
        &[
            Series::new("1990", [47.1, 58.6, 66.3, 69.1, 70.9, 78.8]),
            Series::new("2020", [66.6, 70.2, 74.0, 78.1, 76.6, 84.6]),
        ],
        &ChartStyle {
            kind: ChartKind::Dumbbell,
            width: Some(368.0),
            height: 190.0,
            ..Default::default()
        },
    );
    gap.show(ui, Some(0));

    let c = card(ui, page, "Disk use (GB)");
    chart(
        ui,
        c,
        "Disk use",
        &[
            "Photos", "Videos", "Apps", "Music", "Mail", "Docs", "System", "Games", "Cache",
            "Other",
        ],
        &[Series::new(
            "GB",
            [182.0, 140.0, 64.0, 38.0, 22.0, 18.0, 30.0, 52.0, 9.0, 6.0],
        )],
        &ChartStyle {
            kind: ChartKind::Treemap,
            width: Some(368.0),
            height: 200.0,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Listening by genre");
    let genres: Vec<Series> = [
        ("Pop", 30.0, 0.0),
        ("Rock", 22.0, 1.3),
        ("Hip-hop", 14.0, 2.6),
        ("Jazz", 8.0, 3.9),
        ("Electronic", 12.0, 5.2),
    ]
    .iter()
    .map(|&(name, base, phase)| {
        let v: Vec<f32> = (0..20)
            .map(|i| (base * (1.0 + 0.6 * ((i as f32 * 0.45 + phase).sin()))).max(1.0))
            .collect();
        Series::new(name, v)
    })
    .collect();
    let weeks: Vec<String> = (1..=20).map(|w| format!("W{w}")).collect();
    let weeks: Vec<&str> = weeks.iter().map(|w| w.as_str()).collect();
    chart(
        ui,
        c,
        "Listening by genre",
        &weeks,
        &genres,
        &ChartStyle {
            kind: ChartKind::Streamgraph,
            width: Some(368.0),
            ..Default::default()
        },
    );

    let c = card(ui, page, "Sales mix by quarter (share)");
    chart(
        ui,
        c,
        "Sales mix",
        &["Q1", "Q2", "Q3", "Q4"],
        &[
            Series::new("Online", [42.0, 48.0, 55.0, 61.0]),
            Series::new("Stores", [50.0, 44.0, 38.0, 30.0]),
            Series::new("Partners", [8.0, 9.0, 11.0, 12.0]),
        ],
        &ChartStyle {
            kind: ChartKind::StackedBars,
            offset: StackOffset::Expand,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Interest rate (%)");
    chart(
        ui,
        c,
        "Interest rate",
        &[
            "2018", "2019", "2020", "2021", "2022", "2023", "2024", "2025",
        ],
        &[Series::new(
            "Rate",
            [1.5, 2.25, 0.25, 0.25, 4.25, 5.25, 4.5, 3.75],
        )],
        &ChartStyle {
            kind: ChartKind::Lines,
            curve: Curve::Step,
            width: Some(368.0),
            area: false,
            unit: "%".into(),
            ..Default::default()
        },
    );

    let c = card(ui, page, "Browser share");
    chart(
        ui,
        c,
        "Browser share",
        &["Chrome", "Safari", "Edge", "Firefox", "Other"],
        &[Series::new("Share", [65.0, 18.0, 5.0, 3.0, 9.0])],
        &ChartStyle {
            kind: ChartKind::Donut,
            hole: 0.0,
            height: 130.0,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Checkout funnel");
    chart(
        ui,
        c,
        "Checkout funnel",
        &[
            "Visited",
            "Viewed item",
            "Added to cart",
            "Checked out",
            "Paid",
        ],
        &[Series::new(
            "People",
            [12_400.0, 7_900.0, 3_100.0, 1_450.0, 1_210.0],
        )],
        &ChartStyle {
            kind: ChartKind::Funnel,
            width: Some(368.0),
            height: 170.0,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Quarterly targets ($K)");
    let targets = chart(
        ui,
        c,
        "Quarterly targets",
        &["Revenue", "Profit", "New customers", "Upsell"],
        &[
            Series::new("Actual", [270.0, 68.0, 210.0, 41.0]),
            Series::new("Target", [250.0, 80.0, 190.0, 60.0]),
        ],
        &ChartStyle {
            kind: ChartKind::Bullet,
            width: Some(368.0),
            height: 170.0,
            ..Default::default()
        },
    );
    targets.show(ui, Some(1));

    let c = card(ui, page, "Two phones compared");
    let radar = chart(
        ui,
        c,
        "Two phones compared",
        &["Battery", "Camera", "Screen", "Speed", "Price", "Size"],
        &[
            Series::new("Phone A", [8.0, 9.0, 7.0, 8.5, 4.0, 6.0]),
            Series::new("Phone B", [6.0, 7.0, 8.5, 7.0, 8.0, 8.0]),
        ],
        &ChartStyle {
            kind: ChartKind::Radar,
            width: Some(368.0),
            height: 200.0,
            ..Default::default()
        },
    );
    radar.show(ui, Some(1));

    let c = card(ui, page, "Release plan (weeks)");
    chart(
        ui,
        c,
        "Release plan",
        &["Design", "Backend", "Frontend", "Testing", "Launch"],
        &[
            Series::spans(
                "Plan",
                &[
                    (0.0, 3.0),
                    (2.0, 8.0),
                    (4.0, 10.0),
                    (8.0, 12.0),
                    (12.0, 13.0),
                ],
            ),
            Series::spans(
                "Actual",
                &[
                    (0.0, 4.0),
                    (3.0, 10.0),
                    (5.0, 11.0),
                    (10.0, 14.0),
                    (14.0, 15.0),
                ],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::RangeBars,
            width: Some(368.0),
            height: 190.0,
            ..Default::default()
        },
    );

    let c = card(ui, page, "Demand forecast, with 90% range");
    let months: Vec<&str> = vec!["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
    let mid: Vec<f32> = (0..12)
        .map(|i| 100.0 + 4.0 * i as f32 + 10.0 * (i as f32 * 0.8).sin())
        .collect();
    let lows: Vec<f32> = mid
        .iter()
        .enumerate()
        .map(|(i, v)| v - 3.0 - 1.6 * i as f32)
        .collect();
    let highs: Vec<f32> = mid
        .iter()
        .enumerate()
        .map(|(i, v)| v + 3.0 + 1.6 * i as f32)
        .collect();
    let forecast = chart(
        ui,
        c,
        "Demand forecast",
        &months,
        &[Series::new("Forecast", mid).with_band(lows, highs)],
        &ChartStyle {
            kind: ChartKind::Lines,
            width: Some(368.0),
            ..Default::default()
        },
    );
    forecast.show(ui, Some(8));

    let c = card(ui, page, "Where the time goes");
    let waffle = chart(
        ui,
        c,
        "Where the time goes",
        &["Meetings", "Coding", "Review", "Email", "Planning"],
        &[Series::new("Hours", [12.0, 16.0, 5.0, 4.0, 3.0])],
        &ChartStyle {
            kind: ChartKind::Waffle,
            height: 140.0,
            unit: " h".into(),
            ..Default::default()
        },
    );
    waffle.show(ui, Some(1));

    let c = card(ui, page, "Commits this year");
    let days: Vec<f32> = (0..364u32)
        .map(|d| {
            let weekend = matches!((d + 2) % 7, 5 | 6);
            let busy = ((d as f32 / 40.0).sin() * 0.5 + 0.5) * if weekend { 1.5 } else { 7.0 };
            let u = ((d.wrapping_mul(2654435761)) >> 24) as f32 / 256.0;
            if u < 0.18 {
                0.0
            } else {
                (busy * (0.4 + u)).round()
            }
        })
        .collect();
    let cal = chart(
        ui,
        c,
        "Commits this year",
        &[],
        &[Series::new("Commits", days)],
        &ChartStyle {
            kind: ChartKind::Calendar,
            width: Some(368.0),
            height: 66.0,
            first_weekday: 2,
            ..Default::default()
        },
    );
    cal.show(ui, Some(200));

    let c = card(ui, page, "Causes of death, by month");
    let rose = chart(
        ui,
        c,
        "Causes of death",
        &[
            "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Jan", "Feb", "Mar",
        ],
        &[
            Series::new(
                "Wounds",
                [
                    0.0, 0.0, 0.0, 0.0, 1.0, 81.0, 132.0, 287.0, 114.0, 83.0, 42.0, 32.0,
                ],
            ),
            Series::new(
                "Other",
                [
                    5.0, 9.0, 6.0, 23.0, 30.0, 70.0, 128.0, 106.0, 131.0, 324.0, 361.0, 172.0,
                ],
            ),
            Series::new(
                "Disease",
                [
                    1.0, 12.0, 11.0, 359.0, 828.0, 788.0, 503.0, 844.0, 1725.0, 2761.0, 2120.0,
                    1205.0,
                ],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::Rose,
            height: 220.0,
            ..Default::default()
        },
    );
    rose.show(ui, Some(9));

    let c = card(ui, page, "Market share, 2015 and 2025 (%)");
    let slope = chart(
        ui,
        c,
        "Market share",
        &["2015", "2025"],
        &[
            Series::new("Alpha", [34.0, 22.0]),
            Series::new("Beta", [21.0, 31.0]),
            Series::new("Gamma", [18.0, 19.0]),
            Series::new("Delta", [12.0, 20.0]),
            Series::new("Epsilon", [15.0, 8.0]),
        ],
        &ChartStyle {
            kind: ChartKind::Slope,
            width: Some(368.0),
            height: 200.0,
            ..Default::default()
        },
    );
    slope.show(ui, Some(1));

    let c = card(ui, page, "Signups by region");
    let regions: Vec<Series> = [
        ("EU", 1.0),
        ("US", 1.4),
        ("Asia", 0.7),
        ("LatAm", 0.5),
        ("Africa", 0.3),
        ("Oceania", 0.2),
    ]
    .iter()
    .enumerate()
    .map(|(k, &(name, scale))| {
        let v: Vec<f32> = (0..12)
            .map(|m| {
                (scale * (40.0 + 3.0 * m as f32 + 12.0 * ((m as f32 + k as f32) * 0.7).sin()))
                    .round()
            })
            .collect();
        Series::new(name, v)
    })
    .collect();
    let multiples = chart(
        ui,
        c,
        "Signups by region",
        &["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"],
        &regions,
        &ChartStyle {
            kind: ChartKind::SmallMultiples,
            width: Some(368.0),
            height: 70.0,
            ..Default::default()
        },
    );
    multiples.show(ui, Some(6));

    let c = card(ui, page, "Response time by service (ms)");
    let services = ["Search", "Checkout", "Profile", "Feed"];
    let violins = chart(
        ui,
        c,
        "Response time by service",
        &services,
        &[Series::samples(
            "Response time",
            vec![
                samples(1, 80, 120.0, 20.0, false),
                samples(2, 80, 180.0, 30.0, true),
                samples(3, 80, 90.0, 12.0, false),
                samples(4, 80, 150.0, 45.0, false),
            ],
        )],
        &ChartStyle {
            kind: ChartKind::Violin,
            height: 200.0,
            unit: " ms".into(),
            ..Default::default()
        },
    );
    violins.show(ui, Some(1));

    let c = card(ui, page, "Session length by plan (min)");
    let swarm = chart(
        ui,
        c,
        "Session length by plan",
        &["Free", "Pro", "Team"],
        &[
            Series::samples(
                "Web",
                vec![
                    samples(5, 40, 12.0, 3.0, false),
                    samples(6, 40, 19.0, 4.0, false),
                    samples(7, 30, 24.0, 5.0, false),
                ],
            ),
            Series::samples(
                "App",
                vec![
                    samples(8, 40, 9.0, 2.5, false),
                    samples(9, 40, 15.0, 3.5, false),
                    samples(10, 30, 21.0, 6.0, false),
                ],
            ),
        ],
        &ChartStyle {
            kind: ChartKind::Beeswarm,
            width: Some(368.0),
            height: 200.0,
            unit: " min".into(),
            ..Default::default()
        },
    );
    swarm.show(ui, Some(1));

    let c = card(ui, page, "Daily high by month (°C)");
    let months12 = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug"];
    let highs: Vec<Vec<f32>> = (0..8)
        .map(|m| {
            samples(
                20 + m,
                31,
                4.0 + 18.0 * ((m as f32 - 0.5) / 12.0 * std::f32::consts::PI).sin(),
                2.5,
                m == 3,
            )
        })
        .collect();
    let ridges = chart(
        ui,
        c,
        "Daily high by month",
        &months12,
        &[Series::samples("Daily high", highs)],
        &ChartStyle {
            kind: ChartKind::Ridgeline,
            width: Some(368.0),
            height: 220.0,
            unit: "°".into(),
            ..Default::default()
        },
    );
    ridges.show(ui, Some(5));

    let c = card(ui, page, "App store rank by week");
    let bump = chart(
        ui,
        c,
        "Downloads by week",
        &["W1", "W2", "W3", "W4", "W5", "W6"],
        &[
            Series::new("Notes", [920.0, 880.0, 990.0, 1_100.0, 1_050.0, 1_200.0]),
            Series::new("Tasks", [1_000.0, 1_010.0, 940.0, 900.0, 980.0, 930.0]),
            Series::new("Mail", [700.0, 950.0, 1_020.0, 1_150.0, 1_180.0, 1_160.0]),
            Series::new("Photos", [850.0, 800.0, 760.0, 820.0, 1_060.0, 1_090.0]),
            Series::new("Maps", [600.0, 640.0, 700.0, 680.0, 650.0, 720.0]),
        ],
        &ChartStyle {
            kind: ChartKind::Bump,
            width: Some(368.0),
            height: 190.0,
            ..Default::default()
        },
    );
    bump.show(ui, Some(3));

    let c = card(ui, page, "Sales by market and channel ($M)");
    let mekko = chart(
        ui,
        c,
        "Sales by market and channel",
        &["US", "EU", "Asia", "LatAm"],
        &[
            Series::new("Online", [42.0, 30.0, 34.0, 6.0]),
            Series::new("Retail", [30.0, 22.0, 12.0, 8.0]),
            Series::new("Partners", [18.0, 14.0, 20.0, 3.0]),
        ],
        &ChartStyle {
            kind: ChartKind::Marimekko,
            height: 200.0,
            unit: "M".into(),
            ..Default::default()
        },
    );
    mekko.show(ui, Some(1));

    let c = card(ui, page, "Share price, last 30 days ($)");
    let mut close = 100.0f32;
    let mut noise = samples(40, 120, 0.0, 1.0, false).into_iter();
    let prices: Vec<(f32, f32, f32, f32)> = (0..30)
        .map(|d| {
            let open = close;
            close =
                open + noise.next().unwrap_or(0.0) * 1.6 + 0.15 + if d == 18 { -6.0 } else { 0.0 };
            let high = open.max(close) + noise.next().unwrap_or(0.0).abs() * 1.2;
            let low = open.min(close) - noise.next().unwrap_or(0.0).abs() * 1.2;
            (open, high, low, close)
        })
        .collect();
    let days: Vec<String> = (1..=30).map(|d| format!("Nov {d}")).collect();
    let days: Vec<&str> = days.iter().map(|d| d.as_str()).collect();
    let candles = chart(
        ui,
        c,
        "Share price",
        &days,
        &[Series::ohlc("ACME", &prices)],
        &ChartStyle {
            kind: ChartKind::Candlestick,
            height: 200.0,
            ..Default::default()
        },
    );
    candles.show(ui, Some(18));

    let c = card(ui, page, "Temperature today (°C)");
    let temps: Vec<f32> = (0..24)
        .map(|h| 13.0 + 7.0 * ((h as f32 - 9.0) / 24.0 * std::f32::consts::TAU).sin())
        .collect();
    let hours: Vec<String> = (0..24).map(|h| format!("{h:02}:00")).collect();
    let hours: Vec<&str> = hours.iter().map(|h| h.as_str()).collect();
    chart(
        ui,
        c,
        "Temperature today",
        &hours,
        &[Series::new("Temperature", temps)],
        &ChartStyle {
            kind: ChartKind::Lines,
            width: Some(368.0),
            height: 140.0,
            unit: "°".into(),
            ..Default::default()
        },
    );
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let gpu = threers::gpu::GpuContext::headless_blocking().expect("a GPU");
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let mut ui = Ui::new();
        ui.set_theme(theme);
        let root = ui.root();
        ui.token_style(
            root,
            &[("background", Token::Background), ("color", Token::Text)],
        );
        page(&mut ui, root);
        let mut pass = UiPass::new(&gpu.device);
        ui.layout(W as f32, H as f32, &mut pass.text_measure(1.0));
        // Past the bars' growing in.
        for _ in 0..40 {
            ui.step(0.05);
        }
        ui.layout(W as f32, H as f32, &mut pass.text_measure(1.0));
        let rgba = pass.render_to_rgba(
            &gpu.device,
            &gpu.queue,
            &ui.scene(),
            1.0,
            (W, H),
            if theme == Theme::Light {
                [0.96, 0.96, 0.97, 1.0]
            } else {
                [0.07, 0.08, 0.1, 1.0]
            },
        );
        let path = format!("{dir}/ui_charts_{name}.png");
        std::fs::write(&path, threers::encode_png(W, H, &rgba)).expect("written");
        println!("wrote {path}");
    }
}
