use super::super::*;

fn styled(css: &str) -> Style {
    let mut s = Style::default();
    for d in css.split(';').filter(|d| !d.trim().is_empty()) {
        let (n, v) = d.split_once(':').unwrap();
        assert!(crate::css::try_apply(&mut s, n.trim(), v.trim()), "{d}");
    }
    s
}

/// `margin: auto`: along a flex line it takes the free space (an item
/// pushed to the end, two sharing it), across one it centres; in a
/// block, a box of set width centred, or pushed right.
#[test]
fn auto_margins_take_the_free_space() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, styled("display: block; width: 300px"));
    let row = ui.add_box(
        root,
        styled("display: flex; height: 100px; align-items: flex-start"),
    );
    let a = ui.add_box(row, styled("width: 50px; height: 20px"));
    let b = ui.add_box(
        row,
        styled(
            "width: 50px; height: 20px; margin-left: auto; margin-top: auto; margin-bottom: auto",
        ),
    );
    let shared = ui.add_box(root, styled("display: flex; justify-content: center"));
    let c = ui.add_box(shared, styled("width: 40px; height: 10px; margin: 0 auto"));
    let d = ui.add_box(
        shared,
        styled("width: 60px; height: 10px; margin-left: auto"),
    );
    let centred = ui.add_box(root, styled("width: 100px; height: 10px; margin: 0 auto"));
    let right = ui.add_box(
        root,
        styled("width: 100px; height: 10px; margin-left: auto"),
    );
    ui.layout(300.0, 400.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.rect(a).x, 0.0);
    assert_eq!(
        (ui.rect(b).x, ui.rect(b).y),
        (250.0, 40.0),
        "pushed to the end, centred across"
    );
    // 200 free, three auto margins: c at 66.7, d after c's right one
    assert!(
        (ui.rect(c).x - 200.0 / 3.0).abs() < 0.01,
        "{:?}",
        ui.rect(c)
    );
    assert!((ui.rect(d).x - 240.0).abs() < 0.01, "{:?}", ui.rect(d));
    assert_eq!(ui.rect(centred).x, 100.0);
    assert_eq!(ui.rect(right).x, 200.0);
}

fn px(v: f32) -> Length {
    Length::Px(v)
}

/// Widths that do not add up: 7 px a character, less 1 for each "AV"
/// pair and each space before a "T" (kerning, at a size where a face's
/// is a fraction of that).
struct Kerned;

impl TextMeasure for Kerned {
    fn measure(&mut self, text: &str, _: &Style) -> (f32, f32) {
        let c: Vec<char> = text.chars().collect();
        let kerns = c
            .windows(2)
            .filter(|p| matches!(p, ['A', 'V'] | [' ', 'T']))
            .count();
        (c.len() as f32 * 7.0 - kerns as f32, 16.0)
    }
}

/// [`Kerned`], counting what it measures.
struct Counted(usize);

impl TextMeasure for Counted {
    fn measure(&mut self, text: &str, style: &Style) -> (f32, f32) {
        self.0 += 1;
        Kerned.measure(text, style)
    }
}

#[test]
fn a_paragraph_laid_out_again_is_not_wrapped_again() {
    let text = "A paragraph long enough to wrap over several lines of a narrow box, as a sidebar's hint does, Tea AV VAT".repeat(3);
    for units in [false, true] {
        let mut ui = Ui::new();
        ui.set_layout_units(units);
        let root = ui.root();
        let b = ui.add_box(
            root,
            Style {
                width: px(160.0),
                wrap: true,
                ..Style::default()
            },
        );
        ui.add_text(b, &text);
        let mut first = Counted(0);
        ui.layout(400.0, 800.0, &mut first);
        let lines = ui.rect(b).height;
        // the tree built again, as an app rebuilds it on every change
        let mut ui2 = ui.fresh();
        let root = ui2.root();
        let b2 = ui2.add_box(
            root,
            Style {
                width: px(160.0),
                wrap: true,
                ..Style::default()
            },
        );
        ui2.add_text(b2, &text);
        let mut again = Counted(0);
        ui2.layout(400.0, 800.0, &mut again);
        assert_eq!(ui2.rect(b2).height, lines, "the same lines");
        assert!(
            again.0 * 10 < first.0,
            "units {units}: {} measures again, {} the first time",
            again.0,
            first.0
        );
        // narrower: wrapped anew
        ui2.update_style(b2, |s| s.width = px(120.0));
        ui2.layout(400.0, 800.0, &mut Kerned);
        assert!(ui2.rect(b2).height > lines);
    }
}

#[test]
fn wrapped_lines_fit_and_could_take_no_more_words() {
    let words = [
        "AV", "Tea", "A", "VAT", "word", "T", "AVAV", "longer", "TT", "x",
    ];
    let mut seed = 7u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for case in 0..300 {
        let text: Vec<&str> = (0..5 + next() % 30)
            .map(|_| words[(next() % words.len() as u32) as usize])
            .collect();
        let text = text.join(" ");
        let width = 20.0 + (next() % 200) as f32;
        for units in [false, true] {
            let mut ui = Ui::new();
            ui.set_layout_units(units);
            let root = ui.root();
            let st = Style {
                width: px(width),
                wrap: true,
                ..Style::default()
            };
            let b = ui.add_box(root, st);
            let t = ui.add_text(b, text.clone());
            ui.layout(800.0, 600.0, &mut Kerned);
            let lines = ui.text_lines_of(t);
            assert_eq!(lines.concat(), text, "case {case}: text lost or changed");
            // With layout units a line is measured between its ends'
            // offsets in the whole text, kerning across the break
            // included: only the plain measure is checked here.
            if units {
                continue;
            }
            let w = |s: &str| Kerned.measure(s.trim_end(), &Style::default()).0;
            for (i, l) in lines.iter().enumerate() {
                // A line holding one word may be too wide only when that
                // word was broken to fit (it is then no wider).
                assert!(
                    w(l) <= width + 1e-3
                        || !l.trim().contains(' ') && l.trim().chars().count() == 1,
                    "case {case}: {l:?} wider than {width} in {lines:?}"
                );
                if let Some(next_line) = lines.get(i + 1)
                    && let Some(word) = next_line.split(' ').next()
                {
                    let more = format!("{}{word}", l);
                    assert!(
                        w(&more) > width + 1e-3,
                        "case {case}: {more:?} fits {width}; {lines:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn layout_units_put_boxes_on_the_64th_pixel_grid() {
    assert_eq!(
        (
            layout_unit(976.6199),
            layout_unit(976.63),
            layout_unit(-0.01)
        ),
        (976.0 + 39.0 / 64.0, 976.625, 0.0)
    );
    assert_eq!(
        (
            super::onto_grid(976.62463),
            super::onto_grid(976.6199),
            super::onto_grid(33.359375)
        ),
        (976.625, 976.6199, 33.359375)
    );
    let mut ui = Ui::new();
    ui.set_layout_units(true);
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let kids: Vec<_> = (0..3)
        .map(|_| {
            ui.add_box(
                root,
                Style {
                    flex_grow: 1.0,
                    ..Style::default()
                },
            )
        })
        .collect();
    ui.layout(96.0, 10.0, &mut FixedWidthText(7.0));
    for k in kids {
        let r = ui.rect(k);
        assert_eq!((r.x * 64.0).fract(), 0.0);
        assert_eq!(r.width, 32.0);
    }
}

#[test]
fn layout_units_fit_a_wrapped_line_by_its_offsets_in_the_text() {
    // Glyphs 7.01 wide: "bb" after "a " ends at 4 × 7.01 = 28.04
    // (28.046875 in 1/64 px) and starts at 14.02 (14.03125), so it is
    // 14.015625 wide there, and fits 14.02 where alone (14.02) it would not.
    let mut ui = Ui::new();
    ui.set_layout_units(true);
    let root = ui.root();
    let block = ui.add_box(
        root,
        crate::style! { width: 14.016px; white-space: normal; word-wrap: break-word; },
    );
    let t = ui.add_text(block, "a bb");
    ui.layout(100.0, 100.0, &mut FixedWidthText(7.01));
    assert_eq!(ui.nodes[t.0].lines, vec!["a ", "bb"]);
    ui.set_layout_units(false);
    ui.layout(100.0, 100.0, &mut FixedWidthText(7.01));
    assert_eq!(ui.nodes[t.0].lines, vec!["a ", "b", "b"]);
}

#[test]
fn rows_share_free_space_by_grow_and_respect_margins() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let a = ui.add_box(
        root,
        Style {
            width: px(100.0),
            ..Style::default()
        },
    );
    let b = ui.add_box(
        root,
        Style {
            flex_grow: 1.0,
            margin: Edges::new(0.0, 5.0, 0.0, 5.0),
            ..Style::default()
        },
    );
    let c = ui.add_box(
        root,
        Style {
            flex_grow: 3.0,
            ..Style::default()
        },
    );
    ui.layout(500.0, 50.0, &mut FixedWidthText(7.0));
    assert_eq!(
        ui.rect(a),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0
        }
    );
    // 390 free: 97.5 and 292.5.
    assert_eq!(ui.rect(b).x, 105.0);
    assert_eq!(ui.rect(b).width, 97.5);
    assert_eq!(ui.rect(c).x, 207.5);
    assert_eq!(ui.rect(c).width, 292.5);
}

#[test]
fn content_box_sizing_adds_padding_and_border() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let a = ui.add_box(
        root,
        Style {
            width: px(20.0),
            height: px(18.0),
            padding: Edges::symmetric(0.0, 2.0),
            border: Edges::all(1.0),
            align_self: Some(AlignItems::FlexStart),
            ..Style::default()
        },
    );
    ui.layout(100.0, 100.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.rect(a).width, 26.0);
    assert_eq!(ui.rect(a).height, 20.0);
}

#[test]
fn text_sizes_items_and_shrinks_stop_at_content() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(
        root,
        Style {
            align_items: AlignItems::Center,
            ..Style::flex(FlexDirection::Row)
        },
    );
    let label = ui.add_box(
        root,
        Style {
            padding: Edges::all(1.0),
            ..Style::default()
        },
    );
    let t = ui.add_text(label, "abcd");
    let filler = ui.add_box(
        root,
        Style {
            width: px(1000.0),
            ..Style::default()
        },
    );
    ui.layout(300.0, 40.0, &mut FixedWidthText(7.0));
    // The label keeps its 28 + 2 px; the filler takes the rest.
    assert_eq!(ui.rect(label).width, 30.0);
    assert_eq!(ui.rect(t).width, 28.0);
    assert_eq!(ui.rect(filler).width, 270.0);
    // Centered: 40 tall, the label 1.2·16 + 2.
    assert_eq!(ui.rect(label).y, (40.0 - 21.2) / 2.0);
}

#[test]
fn columns_justify_and_absolute_children_place_by_offsets() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(
        root,
        Style {
            justify_content: JustifyContent::SpaceBetween,
            position: Position::Relative,
            ..Style::flex(FlexDirection::Column)
        },
    );
    let a = ui.add_box(
        root,
        Style {
            height: px(10.0),
            ..Style::default()
        },
    );
    let b = ui.add_box(
        root,
        Style {
            height: px(10.0),
            ..Style::default()
        },
    );
    let abs = ui.add_box(
        root,
        Style {
            position: Position::Absolute,
            right: px(4.0),
            bottom: px(6.0),
            width: px(16.0),
            height: px(16.0),
            ..Style::default()
        },
    );
    ui.layout(200.0, 100.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.rect(a).y, 0.0);
    assert_eq!(ui.rect(b).y, 90.0);
    assert_eq!(ui.rect(a).width, 200.0, "stretched across");
    assert_eq!(
        ui.rect(abs),
        Rect {
            x: 180.0,
            y: 78.0,
            width: 16.0,
            height: 16.0
        }
    );
    assert_eq!(ui.hit_test(185.0, 80.0), Some(abs));
    assert_eq!(ui.hit_test(5.0, 95.0), Some(b));
}

#[test]
fn overflowing_items_centre_and_keep_their_content_size() {
    // neuroglancer's layout buttons: an 18 px border-box button, 6 px
    // padding each side, centring a 15 px wide glyph box that may shrink
    // to its 13 px content and no further.
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Row));
    let button = ui.add_box(
        root,
        Style {
            box_sizing: BoxSizing::BorderBox,
            width: px(18.0),
            height: px(18.0),
            padding: Edges::symmetric(1.0, 6.0),
            border: Edges::all(1.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            align_self: Some(AlignItems::FlexStart),
            ..Style::flex(FlexDirection::Row)
        },
    );
    let inner = ui.add_box(
        button,
        Style {
            width: px(15.0),
            height: px(15.0),
            ..Style::default()
        },
    );
    ui.add_text(inner, "ab");
    ui.layout(100.0, 100.0, &mut FixedWidthText(6.5));
    assert_eq!(
        ui.rect(inner),
        Rect {
            x: 7.0 + (4.0 - 13.0) / 2.0,
            y: 1.5,
            width: 13.0,
            height: 15.0
        }
    );
}

#[test]
fn scrolling_boxes_move_their_content_within_bounds() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Column));
    let list = ui.add_box(root, crate::style! { display: flex; flex-direction: column; height: 50px; overflow: auto; scroll-top: {30.0}; });
    let rows: Vec<_> = (0..4)
        .map(|_| {
            ui.add_box(
                list,
                Style {
                    height: px(20.0),
                    flex_shrink: 0.0,
                    ..Style::default()
                },
            )
        })
        .collect();
    ui.layout(100.0, 100.0, &mut FixedWidthText(7.0));
    // Rows that do not shrink overflow.
    assert_eq!(ui.scroll_extent(list), (80.0, 50.0, 30.0));
    assert_eq!(ui.rect(rows[0]).y, -30.0);
    assert_eq!(ui.hit_test(5.0, 45.0), Some(rows[3]));
    assert_eq!(ui.scroll_container(rows[3]), Some(list));
    // Beyond the end: clamped.
    ui.style_mut(list).scroll_top = 500.0;
    ui.layout(100.0, 100.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.scroll_extent(list).2, 30.0);
}

#[test]
fn text_wraps_at_break_opportunities_then_anywhere() {
    let mut ui = Ui::new();
    let root = ui.root();
    let block = ui.add_box(
        root,
        crate::style! { width: 70px; white-space: normal; word-wrap: break-word; },
    );
    // 10 px a character: "ab://" "cd/" fit in 7, "efghijkl" breaks.
    let t = ui.add_text(block, "ab://\u{200b}cd/\u{200b}efghijklmnop");
    ui.layout(200.0, 200.0, &mut FixedWidthText(10.0));
    assert_eq!(
        ui.nodes[t.0].lines,
        vec!["ab://\u{200b}", "cd/\u{200b}", "efghijk", "lmnop"]
    );
    assert_eq!(ui.rect(t).height, 4.0 * 19.2);
    // Vertical text is as tall as it is long.
    let v = ui.add_box(
        root,
        crate::style! { writing-mode: vertical-lr; position: absolute; },
    );
    let vt = ui.add_text(v, "abc");
    ui.layout(200.0, 200.0, &mut FixedWidthText(10.0));
    assert_eq!((ui.rect(vt).width, ui.rect(vt).height), (19.2, 30.0));
}

/// `text-overflow: ellipsis`: a run too wide for its clipping box keeps
/// what fits before `…`; one that fits is left whole.
#[test]
fn text_overflow_ellipsizes() {
    let mut ui = Ui::new();
    let root = ui.root();
    let narrow = ui.add_box(
        root,
        crate::style! { width: 50px; overflow: hidden; text-overflow: ellipsis; },
    );
    let t = ui.add_text(narrow, "abcdefghij");
    let wide = ui.add_box(
        root,
        crate::style! { width: 200px; overflow: hidden; text-overflow: ellipsis; },
    );
    let u = ui.add_text(wide, "abcdefghij");
    ui.layout(300.0, 200.0, &mut FixedWidthText(10.0));
    assert_eq!(ui.nodes[t.0].lines, vec!["abcd\u{2026}"]);
    assert!(ui.nodes[u.0].lines.is_empty());
    assert_eq!(ui.rect(t).width, 50.0);
}

/// `white-space: pre` keeps the text's own line breaks: the box is as
/// tall as its lines and as wide as the widest, and what follows it
/// moves down; `pre-wrap` wraps each line as well; `normal` and
/// `nowrap` lay it out as one run.
#[test]
fn line_breaks_kept_by_pre_make_the_box_as_tall_as_its_lines() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Column));
    let pre = ui.add_box(
        root,
        crate::style! { white-space: pre; align-self: flex-start; },
    );
    let t = ui.add_text(pre, "one\nthree\ntwo");
    let after = ui.add_box(root, crate::style! { height: 10px; });
    let wrapped = ui.add_box(root, crate::style! { white-space: pre-wrap; width: 50px; });
    let w = ui.add_text(wrapped, "short\nfour more words");
    let run = ui.add_box(
        root,
        crate::style! { white-space: nowrap; align-self: flex-start; },
    );
    let r = ui.add_text(run, "a\nb");
    ui.layout(200.0, 400.0, &mut FixedWidthText(10.0));
    // Three lines of 19.2, as wide as "three".
    assert_eq!(ui.rect(pre).height, 3.0 * 19.2);
    assert_eq!(ui.rect(pre).width, 50.0);
    assert_eq!(ui.rect(after).y, 3.0 * 19.2);
    assert_eq!(ui.text_lines_of(t), vec!["one", "three", "two"]);
    // "short", then "four more words" wrapped at 50 px into three.
    assert_eq!(ui.rect(wrapped).height, 4.0 * 19.2);
    assert_eq!(ui.text_lines_of(w).len(), 4);
    // One run, one line.
    assert_eq!(ui.rect(run).height, 19.2);
    assert_eq!(ui.text_lines_of(r).len(), 1);
}

/// A row's height comes from its items at the widths flexing gives
/// them: a narrow item's wrapped text makes the row two lines tall, and
/// what follows the row moves down.
#[test]
fn rows_are_as_tall_as_their_items_wrap() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Column));
    let row = ui.add_box(
        root,
        crate::style! { display: flex; width: 100px; align-items: flex-start; },
    );
    let a = ui.add_box(row, crate::style! { flex: 1; min-width: 0; });
    ui.add_text(a, "Name");
    let b = ui.add_box(row, crate::style! { flex: 1; min-width: 0; });
    let tb = ui.add_box(b, crate::style! { white-space: normal; });
    // 10 px a character: 50 px wide, "Default value" wraps in three
    // ("Defau", "lt", "value": the word is longer than the line). The
    // row is measured at its own 100 px, not the column's 200.
    ui.add_text(tb, "Default value");
    let after = ui.add_box(root, crate::style! { height: 10px; });
    ui.layout(200.0, 200.0, &mut FixedWidthText(10.0));
    assert_eq!(ui.rect(b).width, 50.0);
    assert_eq!(ui.rect(row).height, 3.0 * 19.2);
    assert_eq!(ui.rect(after).y, 3.0 * 19.2);
}

#[test]
fn negative_margins_pull_boxes_outward() {
    let mut ui = Ui::new();
    let root = ui.root();
    ui.set_style(root, Style::flex(FlexDirection::Column));
    let bar = ui.add_box(
        root,
        Style {
            height: px(20.0),
            margin: Edges::new(0.0, 0.0, 3.0, 0.0),
            ..Style::default()
        },
    );
    let panel = ui.add_box(
        root,
        Style {
            height: px(24.0),
            margin: Edges::new(-1.0, 0.0, 0.0, -5.0),
            ..Style::default()
        },
    );
    ui.layout(1200.0, 800.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.rect(bar).height, 20.0);
    assert_eq!(
        ui.rect(panel),
        Rect {
            x: -5.0,
            y: 22.0,
            width: 1205.0,
            height: 24.0
        }
    );
}
