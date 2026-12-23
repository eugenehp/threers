//! CSS beyond the box model: z-index, transform, transition, text-transform,
//! text-shadow, tabular figures, outline, colour filters, grid areas, and
//! style sheets with selectors, `@media` and `@container`.

use threers_ui::input::{Event, Input};
use threers_ui::stylesheet::Stylesheet;
use threers_ui::{style, Rect, Rgba, Style, TextMeasure, Ui};
use threers_ui::{ArcShape, Painter, TextStyle};

/// What was painted, in order.
#[derive(Default)]
struct Record {
    fills: Vec<(Rect, Rgba)>,
    texts: Vec<(Rect, String, Rgba)>,
    paths: Vec<Rgba>,
}

impl TextMeasure for Record {
    fn measure(&mut self, text: &str, style: &Style) -> (f32, f32) {
        // Digits of different widths, to see tabular figures line up.
        let w: f32 = text.chars().map(|c| if c == '1' { 3.0 } else { 7.0 }).sum();
        (w, style.line_height.unwrap_or(style.font_size * 1.2))
    }
}

impl Painter for Record {
    fn fill_rect(&mut self, r: Rect, c: Rgba) {
        self.fills.push((r, c));
    }
    fn fill_rounded_rect(&mut self, r: Rect, _: f32, _: f32, c: Rgba) {
        self.fills.push((r, c));
    }
    fn stroke_arc(&mut self, _: ArcShape, _: f32, c: Rgba) {
        self.paths.push(c);
    }
    fn text(&mut self, r: Rect, t: &str, s: &TextStyle) {
        self.texts.push((r, t.to_owned(), s.color));
    }
    fn path(&mut self, _: Rect, _: &[String], _: [f32; 4], _: Option<f32>, _: bool, c: Rgba) {
        self.paths.push(c);
    }
}

fn laid(ui: &mut Ui, w: f32) {
    ui.layout(w, 400.0, &mut Record::default());
}

fn painted(ui: &Ui) -> Record {
    let mut r = Record::default();
    ui.paint(&mut r);
    r
}

fn close(a: Rgba, b: Rgba) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
}

#[test]
fn z_index_orders_painting_and_hits() {
    let mut ui = Ui::new();
    let root = ui.root();
    let row = ui.add_box(
        root,
        style! { position: relative; width: 100px; height: 100px; },
    );
    let top = ui.add_box(row, style! { position: absolute; left: 0; top: 0; width: 50px; height: 50px; background: red; z-index: 2; });
    let under = ui.add_box(row, style! { position: absolute; left: 0; top: 0; width: 50px; height: 50px; background: blue; z-index: 1; });
    let below = ui.add_box(
        row,
        style! { width: 50px; height: 50px; background: lime; z-index: -1; },
    );
    laid(&mut ui, 400.0);
    assert_eq!(ui.paint_order(row), [below, under, top]);
    assert_eq!(ui.hit_test(10.0, 10.0), Some(top), "the highest is hit");
    let fills: Vec<Rgba> = painted(&ui).fills.into_iter().map(|f| f.1).collect();
    let red = fills
        .iter()
        .position(|c| close(*c, [1.0, 0.0, 0.0, 1.0]))
        .unwrap();
    let blue = fills
        .iter()
        .position(|c| close(*c, [0.0, 0.0, 1.0, 1.0]))
        .unwrap();
    assert!(blue < red, "blue under red");
    ui.update_style(under, |s| s.z_index = 3);
    laid(&mut ui, 400.0);
    assert_eq!(ui.hit_test(10.0, 10.0), Some(under));
}

#[test]
fn a_transform_turns_and_moves_what_is_painted_and_hit() {
    let mut ui = Ui::new();
    let root = ui.root();
    let b = ui.add_box(root, style! { width: 100px; height: 40px; transform: translate(50px, 20px) scale(2); transform-origin: left top; });
    laid(&mut ui, 400.0);
    let t = ui.transform3d(b).expect("its style's transform");
    assert_eq!(
        (t.translate_x, t.translate_y, t.scale, t.origin),
        (50.0, 20.0, 2.0, (0.0, 0.0))
    );
    // Hit where it is drawn: 50..250 across, 20..100 down.
    assert_eq!(ui.hit_test(240.0, 90.0), Some(b));
    assert_eq!(ui.hit_test(10.0, 10.0), Some(root));
    // `none` takes it away; one set in code since is not touched.
    ui.update_style(b, |s| threers_ui::css::apply(s, "transform", "none"));
    assert!(ui.transform3d(b).is_none());
    ui.update_style(b, |s| {
        threers_ui::css::apply(s, "transform", "rotate(90deg)")
    });
    assert!((ui.transform3d(b).unwrap().rotate_z - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    // A scale that differs across its axes stretches it before it turns:
    // 25..75 across about its middle, and still 40 down.
    ui.update_style(b, |s| {
        threers_ui::css::apply(s, "transform-origin", "center");
        threers_ui::css::apply(s, "transform", "rotate(0deg) scale(0.5, 1)")
    });
    let t = ui.transform3d(b).unwrap();
    assert_eq!((t.scale, t.scale_x, t.scale_y), (1.0, 0.5, 1.0));
    assert_eq!(ui.hit_test(30.0, 35.0), Some(b));
    assert_eq!(ui.hit_test(20.0, 35.0), Some(root));
    let mut s = Style::default();
    assert!(threers_ui::css::try_apply(
        &mut s,
        "transform",
        "scaleX(2) scaleY(3)"
    ));
    let t = s.transform.unwrap();
    assert_eq!((t.scale_x, t.scale_y), (2.0, 3.0));
    // A turn after a stretch would shear it, which it cannot draw.
    assert!(!threers_ui::css::try_apply(
        &mut Style::default(),
        "transform",
        "scale(2, 3) rotate(10deg)"
    ));
}

#[test]
fn a_transition_moves_changes_over_time() {
    let mut ui = Ui::new();
    let root = ui.root();
    let b = ui.add_box(root, style! { width: 100px; height: 40px; opacity: 1; transition: opacity 0.2s, width 400ms ease 100ms; });
    assert!(
        (ui.style(b).transition - 0.5).abs() < 1e-6,
        "the longest, delay and all"
    );
    laid(&mut ui, 400.0);
    ui.update_style(b, |s| {
        s.opacity = 0.0;
        s.width = threers_ui::Length::Px(200.0);
    });
    ui.step(0.25);
    let half = ui.style(b).opacity;
    assert!(half > 0.0 && half < 1.0, "on its way: {half}");
    ui.step(1.0);
    assert_eq!(ui.style(b).opacity, 0.0);
    assert_eq!(ui.style(b).width, threers_ui::Length::Px(200.0));
}

#[test]
fn text_is_shown_transformed_shadowed_and_in_tabular_figures() {
    let mut ui = Ui::new();
    let root = ui.root();
    // (in a row: text as wide as it is, not the line)
    let p = ui.add_box(root, style! { display: flex; text-transform: uppercase; text-shadow: 1px 2px 0 rgba(0,0,0,0.5); });
    let t = ui.add_text(p, "hello world");
    let n = ui.add_box(
        root,
        style! { display: flex; font-variant-numeric: tabular-nums; },
    );
    let num = ui.add_text(n, "1,111");
    laid(&mut ui, 400.0);
    // Laid out as shown: 7 a letter here; the figures as wide as a 0 each.
    assert_eq!(ui.rect(t).width, 77.0);
    assert_eq!(ui.rect(num).width, 4.0 * 7.0 + 7.0);
    let rec = painted(&ui);
    let hello: Vec<&(Rect, String, Rgba)> =
        rec.texts.iter().filter(|t| t.1 == "HELLO WORLD").collect();
    assert_eq!(hello.len(), 2, "its shadow, then it");
    assert_eq!(
        (hello[1].0.x - hello[0].0.x, hello[1].0.y - hello[0].0.y),
        (-1.0, -2.0)
    );
    assert!(close(hello[0].2, [0.0, 0.0, 0.0, 0.5]));
    // Each 1 centred in a 0's width: 2 pixels in from its cell.
    let ones: Vec<f32> = rec
        .texts
        .iter()
        .filter(|t| t.1 == "1")
        .map(|t| t.0.x)
        .collect();
    assert_eq!(ones.len(), 4);
    assert_eq!(ones[2] - ones[1], 7.0, "a cell apart");
    // Inherited by text inside, and reachable from `style!`.
    let s = style! { text-transform: capitalize; };
    assert_eq!(
        threers_ui::TextTransform::Capitalize.apply("the good-life"),
        "The Good-Life"
    );
    assert!(s.text_extras_set);
}

#[test]
fn an_outline_rings_the_box_outside_its_border() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.add_box(root, style! { margin: 20px; width: 100px; height: 40px; outline: 2px solid #00ff00; outline-offset: 3px; });
    laid(&mut ui, 400.0);
    let rec = painted(&ui);
    let green: Vec<Rect> = rec
        .fills
        .iter()
        .filter(|f| close(f.1, [0.0, 1.0, 0.0, 1.0]))
        .map(|f| f.0)
        .collect();
    assert!(!green.is_empty(), "drawn");
    let left = green.iter().map(|r| r.x).fold(f32::MAX, f32::min);
    let right = green.iter().map(|r| r.x + r.width).fold(f32::MIN, f32::max);
    assert_eq!((left, right), (15.0, 125.0), "5 pixels out each side");
    let s = style! { outline: none; };
    assert!(s.outline.is_none());
}

#[test]
fn colour_filters_change_what_a_box_and_its_content_paint() {
    let mut ui = Ui::new();
    let root = ui.root();
    let gray = ui.add_box(
        root,
        style! { width: 50px; height: 50px; background: red; filter: grayscale(100%); },
    );
    let inner = ui.add_box(
        gray,
        style! { width: 10px; height: 10px; background: blue; },
    );
    let _ = inner;
    ui.add_box(root, style! { width: 50px; height: 50px; background: red; filter: invert(1) drop-shadow(2px 2px 0 #000); });
    ui.add_box(root, style! { width: 50px; height: 50px; background: red; });
    laid(&mut ui, 400.0);
    let rec = painted(&ui);
    let colors: Vec<Rgba> = rec.fills.iter().map(|f| f.1).collect();
    // Red and blue as grey (by their luminance), red inverted to cyan,
    // and a red box outside both as it is.
    assert!(
        colors.iter().any(|c| close(*c, [0.213, 0.213, 0.213, 1.0])),
        "{colors:?}"
    );
    assert!(colors.iter().any(|c| close(*c, [0.072, 0.072, 0.072, 1.0])));
    assert!(colors.iter().any(|c| close(*c, [0.0, 1.0, 1.0, 1.0])));
    assert!(colors.iter().any(|c| close(*c, [1.0, 0.0, 0.0, 1.0])));
    let f = style! { filter: blur(4px) brightness(150%) hue-rotate(0.5turn); };
    assert_eq!(f.blur, 4.0);
    assert_eq!(f.filters.len(), 2);
}

#[test]
fn grid_areas_place_children_by_name() {
    let mut ui = Ui::new();
    let root = ui.root();
    let g = ui.add_box(root, style! { display: grid; width: 300px; grid-template-columns: 100px 1fr; grid-template-rows: 40px 100px 30px; grid-template-areas: "head head" "side main" "foot foot"; });
    let main = ui.add_box(g, style! { grid-area: main; });
    let head = ui.add_box(g, style! { grid-area: head; });
    let side = ui.add_box(g, style! { grid-area: side; });
    let foot = ui.add_box(g, style! { grid-area: foot; });
    laid(&mut ui, 400.0);
    let r = |n| {
        let r = ui.rect(n);
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(r(head), (0.0, 0.0, 300.0, 40.0));
    assert_eq!(r(side), (0.0, 40.0, 100.0, 100.0));
    assert_eq!(r(main), (100.0, 40.0, 200.0, 100.0));
    assert_eq!(r(foot), (0.0, 140.0, 300.0, 30.0));
}

#[test]
fn a_sheet_styles_by_selector_and_specificity() {
    let mut ui = Ui::new();
    let root = ui.root();
    let sheet = Stylesheet::parse(
        "
        li { height: 10px }
        ul > li:first-child { height: 20px }
        li.big { height: 30px }
        #special { height: 40px }
        li:nth-child(even) { opacity: 0.5 }
        li + li { padding-top: 1px }
        li:not(.big) { padding-left: 2px }
        .menu li { padding-right: 3px }
    ",
    )
    .unwrap();
    assert!(sheet.warnings.is_empty(), "{:?}", sheet.warnings);
    ui.add_stylesheet(root, sheet);
    let menu = ui.add_box(root, style! {});
    ui.set_tag(menu, "ul");
    ui.add_class(menu, "menu");
    let items: Vec<_> = (0..4)
        .map(|_| {
            let li = ui.add_box(menu, style! {});
            ui.set_tag(li, "li");
            li
        })
        .collect();
    ui.add_class(items[2], "big");
    ui.set_element_id(items[3], "special");
    ui.add_class(items[3], "big");
    laid(&mut ui, 400.0);
    let h: Vec<f32> = items.iter().map(|&i| ui.rect(i).height).collect();
    // padding-top (1) on all but the first is in the height too.
    assert_eq!(h, [20.0, 11.0, 31.0, 41.0]);
    let op: Vec<f32> = items.iter().map(|&i| ui.style(i).opacity).collect();
    assert_eq!(op, [1.0, 0.5, 1.0, 0.5]);
    let pl: Vec<f32> = items.iter().map(|&i| ui.style(i).padding.left).collect();
    assert_eq!(pl, [2.0, 2.0, 0.0, 0.0]);
    assert!(items.iter().all(|&i| ui.style(i).padding.right == 3.0));
    // Classes changed: restyled at the next layout.
    ui.remove_class(items[2], "big");
    laid(&mut ui, 400.0);
    assert_eq!(ui.rect(items[2]).height, 11.0);
    // A node added later is styled too, and the last child is another now.
    let li = ui.add_box(menu, style! {});
    ui.set_tag(li, "li");
    laid(&mut ui, 400.0);
    assert_eq!(ui.rect(li).height, 11.0);
    // Queries.
    assert_eq!(ui.query_selector(root, "#special"), Some(items[3]));
    assert_eq!(
        ui.query_selector_all(root, "ul li:nth-child(odd)"),
        [items[0], items[2], li]
    );
}

#[test]
fn inline_style_wins_and_code_state_styles_go_over() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.add_stylesheet(
        root,
        Stylesheet::parse(".b { width: 50px; height: 20px; opacity: 0.5 }").unwrap(),
    );
    let b = ui.add_box(root, style! { width: 10px; });
    ui.add_class(b, "b");
    ui.set_inline_style(b, "width: 70px");
    laid(&mut ui, 400.0);
    assert_eq!(ui.rect(b).width, 70.0, "its own over the sheet's");
    assert_eq!(
        ui.rect(b).height,
        20.0,
        "the sheet's over what it was built with"
    );
    ui.remove_stylesheets(root);
    laid(&mut ui, 400.0);
    assert_eq!(ui.rect(b).height, 0.0, "back to its own");
}

#[test]
fn pseudo_classes_and_media_follow_state_and_window() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.add_stylesheet(
        root,
        Stylesheet::parse(
            "
            .card { width: 100px; height: 50px; background: #111 }
            .card:hover { background: #eee }
            .card:hover .title { opacity: 0.25 }
            @media (max-width: 500px) { .card { width: 40px } }
            @media (prefers-color-scheme: dark) { .card { height: 60px } }
        ",
        )
        .unwrap(),
    );
    let card = ui.add_box(root, style! {});
    ui.add_class(card, "card");
    let title = ui.add_box(card, style! { height: 10px; });
    ui.add_class(title, "title");
    let mut input: Input<()> = Input::new();
    laid(&mut ui, 800.0);
    assert_eq!(ui.rect(card).width, 100.0);
    input.dispatch(&mut ui, &mut (), Event::PointerMove { x: 10.0, y: 10.0 });
    input.sync_states(&mut ui);
    assert_eq!(
        ui.style(card).background.map(|c| (c[0] * 255.0).round()),
        Some(238.0)
    );
    assert_eq!(ui.style(title).opacity, 0.25, "the card hovered, its title");
    input.dispatch(&mut ui, &mut (), Event::PointerMove { x: 300.0, y: 300.0 });
    input.sync_states(&mut ui);
    assert_eq!(ui.style(title).opacity, 1.0);
    laid(&mut ui, 500.0);
    assert_eq!(ui.rect(card).width, 40.0, "max-width takes 500 itself");
    laid(&mut ui, 501.0);
    assert_eq!(ui.rect(card).width, 100.0);
    ui.set_theme(threers_ui::states::Theme::Dark);
    laid(&mut ui, 800.0);
    assert_eq!(ui.rect(card).height, 60.0);
}

#[test]
fn container_queries_follow_the_containers_width() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.add_stylesheet(
        root,
        Stylesheet::parse(
            "
            .panel { container-type: inline-size }
            .item { height: 10px }
            @container (min-width: 300px) { .item { height: 30px } }
        ",
        )
        .unwrap(),
    );
    let panel = ui.add_box(root, style! { width: 50%; });
    ui.add_class(panel, "panel");
    let item = ui.add_box(panel, style! {});
    ui.add_class(item, "item");
    laid(&mut ui, 800.0);
    assert_eq!(ui.rect(item).height, 30.0, "the panel is 400 wide");
    laid(&mut ui, 400.0);
    assert_eq!(ui.rect(item).height, 10.0, "200 wide");
}

#[test]
fn a_decoration_given_later_reaches_the_text() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.add_stylesheet(
        root,
        Stylesheet::parse(".done .title { text-decoration: line-through }").unwrap(),
    );
    let row = ui.add_box(root, style! {});
    let title = ui.add_box(row, style! {});
    ui.add_class(title, "title");
    let text = ui.add_text(title, "milk");
    laid(&mut ui, 400.0);
    assert!(!ui.style(text).line_through);
    ui.add_class(row, "done");
    laid(&mut ui, 400.0);
    assert!(
        ui.style(text).line_through,
        "struck through once its row is done"
    );
    ui.remove_class(row, "done");
    laid(&mut ui, 400.0);
    assert!(!ui.style(text).line_through);
}
