use super::super::*;

#[derive(Default)]
struct Record(Vec<String>);

impl TextMeasure for Record {
    fn measure(&mut self, text: &str, style: &Style) -> (f32, f32) {
        FixedWidthText(7.0).measure(text, style)
    }
}

impl Painter for Record {
    fn fill_rect(&mut self, r: Rect, c: Rgba) {
        self.0.push(format!(
            "rect {} {} {} {} {:?}",
            r.x, r.y, r.width, r.height, c
        ));
    }
    fn fill_rounded_rect(&mut self, r: Rect, rx: f32, ry: f32, c: Rgba) {
        self.0.push(format!(
            "round {} {} {} {} {rx} {ry} {:?}",
            r.x, r.y, r.width, r.height, c
        ));
    }
    fn text(&mut self, r: Rect, t: &str, s: &TextStyle) {
        self.0
            .push(format!("text {} {} {t} {}", r.x, r.y, s.css_font()));
    }
    fn path(&mut self, r: Rect, d: &[String], _: [f32; 4], _: Option<f32>, _: bool, _: Rgba) {
        self.0.push(format!("path {} {} {}", r.x, r.y, d.len()));
    }
}

#[test]
fn paints_background_borders_then_content_in_tree_order() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let item = ui.add_box(
        root,
        Style {
            background: Some([0.0, 0.0, 0.0, 1.0]),
            border: Edges::all(1.0),
            border_color: [0.5, 0.5, 0.5, 1.0],
            padding: Edges::symmetric(0.0, 2.0),
            font_size: 13.0,
            opacity: 0.5,
            ..Style::default()
        },
    );
    ui.add_text(item, "ab");
    let mut rec = Record::default();
    ui.layout(100.0, 20.0, &mut rec);
    ui.paint(&mut rec);
    assert_eq!(rec.0[0], "rect 0 0 20 20 [0.0, 0.0, 0.0, 0.5]");
    assert_eq!(rec.0.len(), 6, "{:?}", rec.0);
    assert_eq!(rec.0[5], "text 3 1 ab 400 13px sans-serif");
}

/// Right to left, a line starts at the right end of its box: a short
/// label in a wide box sits against the right edge, as Hebrew reads.
#[test]
fn right_to_left_text_starts_at_the_right() {
    let x_of_text = |rtl: bool| {
        let mut ui = Ui::new();
        if rtl {
            ui.set_layout_direction(crate::environment::LayoutDirection::RightToLeft);
        }
        let root = ui.root();
        ui.set_style(root, Style::flex(FlexDirection::Column));
        ui.add_text(root, "ab");
        let mut rec = Record::default();
        ui.layout(100.0, 20.0, &mut rec);
        ui.paint(&mut rec);
        let line = rec
            .0
            .iter()
            .find(|l| l.starts_with("text "))
            .unwrap()
            .clone();
        line.split(' ').nth(1).unwrap().parse::<f32>().unwrap()
    };
    assert_eq!(x_of_text(false), 0.0);
    let x = x_of_text(true);
    assert!(x > 50.0 && x < 100.0, "{x}");
}

/// `border-radius: 8px 0 0 8px` over a background, with a border: the
/// border's colour as the box's outline, the background inset, each
/// with its corners (as paths), and no square border over them.
#[test]
fn corners_apart_are_drawn_as_their_outline() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let mut style = Style {
        width: Length::Px(40.0),
        height: Length::Px(20.0),
        box_sizing: BoxSizing::BorderBox,
        background: Some([1.0; 4]),
        border: Edges::all(1.0),
        border_color: [0.5, 0.5, 0.5, 1.0],
        ..Style::default()
    };
    assert!(crate::css::try_apply(
        &mut style,
        "border-radius",
        "8px 0 0 8px"
    ));
    ui.add_box(root, style);
    let mut rec = Record::default();
    ui.layout(100.0, 20.0, &mut rec);
    ui.paint(&mut rec);
    assert_eq!(rec.0, ["path 0 0 1", "path 1 1 1"]);
    // the outline: round at the left, square at the right
    let d = crate::paint::corners_path(40.0, 20.0, [8.0, 0.0, 0.0, 8.0]);
    assert!(d.starts_with("M8 0 L40 0 L40 20 L8 20 C"), "{d}");
    assert!(d.ends_with(" Z"));
}

#[test]
fn rounded_borders_are_the_box_then_the_background_inset() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    ui.add_box(
        root,
        Style {
            width: Length::Px(13.0),
            height: Length::Px(13.0),
            box_sizing: BoxSizing::BorderBox,
            background: Some([1.0; 4]),
            border: Edges::all(1.0),
            border_color: [0.5, 0.5, 0.5, 1.0],
            border_radius: Length::Px(2.0),
            ..Style::default()
        },
    );
    let mut rec = Record::default();
    ui.layout(100.0, 20.0, &mut rec);
    ui.paint(&mut rec);
    assert_eq!(
        rec.0,
        [
            "round 0 0 13 13 2 2 [0.5, 0.5, 0.5, 1.0]",
            "round 1 1 11 11 1 1 [1.0, 1.0, 1.0, 1.0]"
        ]
    );
}

#[test]
fn circles_round_trip_through_path_data() {
    let d = super::super::circle_path(9.0, 6.0, 2.0);
    assert_eq!(d, "M11 6A2 2 0 1 1 7 6A2 2 0 1 1 11 6Z");
    assert_eq!(super::super::parse_circle(&d), Some((9.0, 6.0, 2.0)));
    assert_eq!(super::super::parse_circle("M11 6A2 2 0 1 1 7 6Z"), None);
}

#[test]
fn a_dashed_border_is_dashes_all_round() {
    let mut p = Record::default();
    crate::paint::dashes(
        &mut p,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 40.0,
        },
        8.0,
        1.0,
        [0.0, 0.0, 0.0, 1.0],
    );
    let rects: Vec<[f32; 2]> =
        p.0.iter()
            .map(|l| {
                let v: Vec<f32> = l
                    .split(' ')
                    .skip(1)
                    .take(2)
                    .map(|x| x.parse().unwrap())
                    .collect();
                [v[0], v[1]]
            })
            .collect();
    // on the outline everywhere
    assert!(rects.iter().all(|&[x, y]| x <= 1.0
        || y <= 1.0
        || x >= 98.0
        || y >= 38.0
        || (x < 9.0 || x > 90.0) && (y < 9.0 || y > 30.0)));
    // along the top, in dashes with gaps between
    let top: Vec<f32> = rects
        .iter()
        .filter(|r| r[1] < 0.5 && r[0] > 10.0 && r[0] < 90.0)
        .map(|r| r[0])
        .collect();
    assert!(
        top.len() > 40 && top.len() < 140,
        "{} steps along the top",
        top.len()
    );
    assert!(top.windows(2).any(|w| w[1] - w[0] > 2.0), "with gaps");
}
