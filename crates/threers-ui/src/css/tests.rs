/// `letter-spacing` in pixels or `em` (of the size given before it),
/// `normal` none; a child box takes its parent's.
#[test]
fn letter_spacing_is_read_and_inherited() {
    let mut s = Style::default();
    assert!(try_apply(&mut s, "letter-spacing", "1.5px"));
    assert_eq!(s.letter_spacing, 1.5);
    s.font_size = 20.0;
    assert!(try_apply(&mut s, "letter-spacing", "0.1em"));
    assert!((s.letter_spacing - 2.0).abs() < 1e-5);
    assert!(try_apply(&mut s, "letter-spacing", "normal"));
    assert_eq!(s.letter_spacing, 0.0);
    let mut ui = crate::Ui::new();
    let root = ui.root();
    let parent = ui.add_box(root, crate::style! { font-size: 12px; });
    ui.set_style(parent, {
        let mut p = ui.style(parent).clone();
        assert!(try_apply(&mut p, "letter-spacing", "2px"));
        p
    });
    let child = ui.add_box(parent, Style::default());
    assert_eq!(ui.style(child).letter_spacing, 2.0, "inherited");
}

#[test]
fn inset_side_borders_equal_radii_outline_none_visibility() {
    let mut s = Style::default();
    assert!(try_apply(&mut s, "inset", "1px 2px"));
    assert_eq!(
        (s.top, s.right, s.bottom, s.left),
        (
            Length::Px(1.0),
            Length::Px(2.0),
            Length::Px(1.0),
            Length::Px(2.0)
        )
    );
    assert!(try_apply(&mut s, "inset", "0"));
    assert_eq!(s.left, Length::Px(0.0));
    assert!(try_apply(&mut s, "border-left-width", "3px"));
    assert_eq!((s.border.left, s.border.top), (3.0, 0.0));
    assert!(try_apply(&mut s, "border-radius", "6px 6px 6px 6px"));
    assert_eq!((s.border_radius, s.corner_radii), (Length::Px(6.0), None));
    assert!(try_apply(&mut s, "border-radius", "8px 0 0 8px"));
    assert_eq!(
        s.corner_radii,
        Some([
            Length::Px(8.0),
            Length::Px(0.0),
            Length::Px(0.0),
            Length::Px(8.0)
        ])
    );
    assert_eq!(
        s.border_radius,
        Length::Px(0.0),
        "the smallest, for a shadow or a clip"
    );
    assert!(try_apply(&mut s, "border-top-right-radius", "4px"));
    assert_eq!(s.corner_radii.unwrap()[1], Length::Px(4.0));
    assert!(try_apply(&mut s, "border-radius", "3px"));
    assert_eq!((s.border_radius, s.corner_radii), (Length::Px(3.0), None));
    assert!(try_apply(&mut s, "outline", "none"));
    assert_eq!(s.outline, None);
    assert!(try_apply(&mut s, "outline", "2px solid red"));
    assert_eq!(
        s.outline.map(|o| (o.width, o.color)),
        Some((2.0, [1.0, 0.0, 0.0, 1.0]))
    );
    s.opacity = 0.5;
    assert!(try_apply(&mut s, "visibility", "visible"));
    assert_eq!(s.opacity, 0.5);
    assert!(try_apply(&mut s, "visibility", "hidden"));
    assert!(s.opacity == 0.0 && !s.pointer_events);
}

use super::*;

#[test]
fn a_bare_line_height_is_times_the_font_size() {
    let mut s = Style::default();
    apply(&mut s, "font-size", "20px");
    apply(&mut s, "line-height", "1.5");
    assert_eq!(s.line_height, Some(30.0));
    apply(&mut s, "line-height", "18px");
    assert_eq!(s.line_height, Some(18.0));
    apply(&mut s, "line-height", "normal");
    assert_eq!(s.line_height, None);
}

#[test]
fn parses_css_values() {
    assert_eq!(length("12px"), Some(Length::Px(12.0)));
    assert_eq!(length("-1.5px"), Some(Length::Px(-1.5)));
    assert_eq!(length("20%"), Some(Length::Percent(20.0)));
    assert_eq!(
        color("#9a7518"),
        Some([154.0 / 255.0, 117.0 / 255.0, 24.0 / 255.0, 1.0])
    );
    assert_eq!(color("#f00"), Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(color("rgba(0, 0, 0, 0.3)"), Some([0.0, 0.0, 0.0, 0.3]));
    assert_eq!(
        edges("1px 1px 1px 5px"),
        Some(Edges::new(1.0, 1.0, 1.0, 5.0))
    );
    // One edge's border.
    let mut e = Style::default();
    apply(&mut e, "border-left", "2px solid #181818");
    apply(&mut e, "border-bottom", "3px");
    assert_eq!(e.border, Edges::new(0.0, 0.0, 3.0, 2.0));
    assert_eq!(e.border_color, color("#181818").unwrap());
    // dashed, in the shorthand or on its own
    apply(&mut e, "border", "1px dashed #000000");
    assert!(e.border_dashed && e.border == Edges::all(1.0));
    apply(&mut e, "border-style", "solid");
    assert!(!e.border_dashed);
    assert_eq!(normalize("- 1 px"), "-1 px");
    assert_eq!(normalize("rgba (0 , 0 , 0 , 0.3)"), "rgba(0, 0, 0, 0.3)");
    assert_eq!(normalize("# 222"), "#222");
    assert_eq!(normalize("sans - serif"), "sans-serif");
    assert_eq!(normalize("0 - 5px"), "0 -5px");
    assert_eq!(normalize("flex - start"), "flex-start");
}

/// Every property the parser reads, `style!` knows (and so lets it
/// compile): the list kept as the parser grows.
#[test]
fn the_macro_knows_every_property() {
    let src = include_str!("../css.rs");
    let body = &src[src.find("pub fn try_apply(").unwrap()..];
    let body = &body[..body[10..].find("\npub fn ").unwrap() + 10];
    let mut missing = vec![];
    for line in body
        .lines()
        .filter(|l| l.starts_with("            \"") && l.contains("=>"))
    {
        // (the names, not what a guard compares the value with)
        let arm = line
            .split("=>")
            .next()
            .unwrap()
            .split(" if ")
            .next()
            .unwrap();
        for name in arm
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|n| !n.starts_with('-'))
        {
            if !__known_property(name) {
                missing.push(name.to_owned());
            }
        }
    }
    assert!(missing.is_empty(), "add to KNOWN_PROPERTIES: {missing:?}");
    // and nothing it knows that the parser does not read: a name of its
    // own, or a side of `margin` or `padding`, or a logical one
    for name in KNOWN_PROPERTIES {
        let side =
            name.starts_with("margin-") || name.starts_with("padding-") || name.contains("inline");
        assert!(
            side || src.contains(&format!("\"{name}\"")),
            "{name} is known but never read"
        );
    }
    assert!(
        __known_property("font-size-")
            && __known_property("margin-inline-start-")
            && __known_property("border-beam-speed-")
    );
    assert!(!__known_property("font-sise-") && !__known_property("colour-"));
}

#[test]
fn the_macro_reads_like_css() {
    let hover = true;
    let s = crate::style! {
        position: absolute;
        top: 0; left: 0; right: 0; bottom: 16px;
        min-width: 18px;
        padding: 0 2px;
        margin-top: -1px;
        align-items: center;
        justify-content: space-between;
        border-radius: 20%;
    };
    let _ = s;
    let t = crate::style! {
        ..crate::Style::flex(FlexDirection::Column);
        font-family: monospace;
        font-size: 13px;
        font-weight: 900;
        color: {if hover { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }};
        background: {None};
        border: 1px solid #ccc;
        overflow: hidden;
        filter: blur(9.6px);
        text-decoration: line-through;
        flex: 1;
    };
    assert_eq!(t.flex_direction, FlexDirection::Column);
    assert_eq!(t.font_family, "monospace");
    assert_eq!(t.font_weight, FontWeight::Weight(900));
    assert_eq!(t.color, [1.0; 4]);
    assert_eq!(t.border, Edges::all(1.0));
    assert!(t.clip && t.line_through);
    assert_eq!(t.blur, 9.6);
    assert_eq!(
        (t.flex_grow, t.flex_shrink, t.flex_basis),
        (1.0, 1.0, Length::Percent(0.0))
    );
}
