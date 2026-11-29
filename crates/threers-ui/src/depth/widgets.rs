//! Widgets in depth: a card that flips, a deck of cards swiped away, a
//! cube turned face to face, a split-flap board.

use super::*;

/// A card with two faces, turned over (about its vertical axis) when
/// `flipped` changes: by a click, a tap, Space or Enter on it, or the app.
pub struct FlipCard {
    pub card: NodeId,
    pub front: NodeId,
    pub back: NodeId,
}

/// A card under `parent` (give it a size), `front` and `back` filled by the
/// closures; `label` names it for assistive technology, which hears the
/// face showing as its value and only that face's content.
#[allow(clippy::too_many_arguments)]
pub fn flip_card<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    flipped: Binding<S, bool>,
    front: impl FnOnce(&mut Ui, NodeId),
    back: impl FnOnce(&mut Ui, NodeId),
) -> FlipCard {
    let card = ui.add_box(parent, style! { position: relative; cursor: pointer; });
    let face = style! { position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; box-sizing: border-box; border-radius: 12px; overflow: hidden; display: flex; flex-direction: column; };
    let f = ui.add_box(card, face.clone());
    let b = ui.add_box(card, face);
    for n in [f, b] {
        ui.token_style(
            n,
            &[
                ("background", crate::environment::Token::Raised),
                ("color", crate::environment::Token::Text),
            ],
        );
    }
    front(ui, f);
    back(ui, b);
    ui.set_transform3d(
        card,
        Transform3d {
            shadow: true,
            glare: true,
            ..Transform3d::default()
        },
    );
    ui.set_transform3d(
        f,
        Transform3d {
            hide_backface: true,
            ..Transform3d::default()
        },
    );
    // The back is turned half round within the card: when the card turns
    // over, it faces the viewer the right way round.
    ui.set_transform3d(
        b,
        Transform3d {
            rotate_y: std::f32::consts::PI,
            hide_backface: true,
            ..Transform3d::default()
        },
    );
    let mut sem = Semantics::new(Role::Button).label(label);
    sem.description = Some("Flips the card".into());
    ui.set_semantics(card, sem);
    ui.focus_visible_style(card, "box-shadow: 0 0 0 2px var(--focus)");
    let fl = flipped.clone();
    input.on_click(card, move |s, _, _| {
        let now = !fl.get(s);
        fl.set(s, now);
    });
    let show = move |ui: &mut Ui, over: bool, animate: bool| {
        let to = if over { std::f32::consts::PI } else { 0.0 };
        if animate && !ui.reduce_motion() {
            // A spring: turned back half way, it reverses from where it is.
            ui.spring_to(card, Property::RotateY, to, Spring::new(120.0, 16.0, 1.0));
        } else if let Some(mut t) = ui.transform3d(card) {
            t.rotate_y = to;
            ui.set_transform3d(card, t);
        }
        // Only the face showing is read.
        ui.semantics_mut(f).hidden = over;
        ui.semantics_mut(b).hidden = !over;
        ui.semantics_mut(card).value = Some(if over { "Back" } else { "Front" }.into());
    };
    let mut shown = flipped.get(state);
    show(ui, shown, false);
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(card) {
            return false;
        }
        let now = flipped.get(s);
        if now != shown {
            shown = now;
            show(ui, now, true);
        }
        true
    });
    FlipCard {
        card,
        front: f,
        back: b,
    }
}

/// Which way a card was swiped off a [`card_deck`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeDirection {
    Left,
    Right,
}

/// A stack of cards, the top one dragged off to either side (it tips as it
/// goes, and flies off past a third of its width, or springs back), the
/// next coming up from under it. The cards are `cards`' first entries;
/// a swiped one is taken out of it and `on_swipe` hears which way. The
/// arrow keys swipe the top card, and assistive technology is offered
/// "Swipe left" and "Swipe right" on it.
pub struct CardDeck {
    pub deck: NodeId,
}

/// Cards showing at once.
const DECK_DEPTH: usize = 3;

pub fn card_deck<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    label: &str,
    cards: Binding<S, Vec<String>>,
    build: impl Fn(&mut Ui, NodeId, &str) + 'static,
    on_swipe: impl FnMut(&mut S, &str, SwipeDirection) + 'static,
) -> CardDeck {
    use std::cell::RefCell;
    let deck = ui.add_box(parent, style! { position: relative; });
    ui.set_semantics(deck, Semantics::new(Role::List).label(label).tab_index(0));
    ui.focus_visible_style(deck, "box-shadow: 0 0 0 2px var(--focus)");
    // The cards built, top first.
    let built: Rc<RefCell<Vec<(String, NodeId)>>> = Rc::default();
    let drag: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let on_swipe = Rc::new(RefCell::new(on_swipe));
    // The top card off to `dir`: out of the state, flying off.
    let fly = {
        let (built, cards, on_swipe) = (built.clone(), cards.clone(), on_swipe.clone());
        Rc::new(move |s: &mut S, ui: &mut Ui, dir: SwipeDirection| {
            let top = {
                let mut b = built.borrow_mut();
                if b.is_empty() {
                    return;
                }
                b.remove(0)
            };
            let w = ui.rect(deck).width.max(1.0);
            let sign = if dir == SwipeDirection::Right {
                1.0
            } else {
                -1.0
            };
            let spring = Spring::new(120.0, 18.0, 1.0);
            ui.spring_to(top.1, Property::Left, sign * w * 1.6, spring);
            if let Some(t) = ui.transform3d(top.1) {
                ui.set_transform3d(
                    top.1,
                    Transform3d {
                        rotate_z: t.rotate_z,
                        ..t
                    },
                );
            }
            ui.remove_with(top.1, crate::transitions::Transition::Fade, 0.4);
            let mut list = cards.get(s);
            if let Some(i) = list.iter().position(|c| *c == top.0) {
                list.remove(i);
            }
            cards.set(s, list);
            (on_swipe.borrow_mut())(s, &top.0, dir);
        })
    };
    // Dragged: the top card follows, tipping; let go, it goes or comes back.
    let (b, d, f) = (built.clone(), drag.clone(), fly.clone());
    input.on(deck, Phase::Bubble, move |s, ui, e, cx| {
        let Some(&(_, top)) = b.borrow().first() else {
            return;
        };
        match *e {
            Event::PointerDown { x, y, .. } => {
                d.set(Some((x, y)));
                cx.capture_pointer();
            }
            Event::PointerMove { x, y } => {
                if let Some((x0, y0)) = d.get() {
                    let w = ui.rect(deck).width.max(1.0);
                    let (dx, dy) = (x - x0, y - y0);
                    ui.update_style(top, |st| {
                        st.unmirrored = true;
                        st.left = crate::Length::Px(dx);
                        st.top = crate::Length::Px(dy * 0.3);
                    });
                    if let Some(t) = ui.transform3d(top) {
                        ui.set_transform3d(
                            top,
                            Transform3d {
                                rotate_z: dx / w * 0.35,
                                ..t
                            },
                        );
                    }
                }
            }
            Event::PointerUp { x, .. } => {
                if let Some((x0, _)) = d.take() {
                    let w = ui.rect(deck).width.max(1.0);
                    let dx = x - x0;
                    if dx.abs() > w / 3.0 {
                        f(
                            s,
                            ui,
                            if dx > 0.0 {
                                SwipeDirection::Right
                            } else {
                                SwipeDirection::Left
                            },
                        );
                    } else {
                        let spring = Spring::snappy();
                        ui.spring_to(top, Property::Left, 0.0, spring);
                        ui.spring_to(top, Property::Top, 0.0, spring);
                        if let Some(t) = ui.transform3d(top) {
                            ui.set_transform3d(top, Transform3d { rotate_z: 0.0, ..t });
                        }
                    }
                }
            }
            _ => {}
        }
    });
    let f = fly.clone();
    input.on_key(deck, move |s, ui, key, _, _| {
        let dir = match key {
            "ArrowLeft" => SwipeDirection::Left,
            "ArrowRight" => SwipeDirection::Right,
            _ => return false,
        };
        f(s, ui, dir);
        true
    });
    // The cards showing kept as the state's first ones, stacked.
    let build = Rc::new(build);
    let mut offered: Option<NodeId> = None;
    // The cards as last stacked (a fling takes one out between syncs).
    let mut stacked: Vec<NodeId> = vec![];
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(deck) {
            return false;
        }
        let want: Vec<String> = cards.get(s).into_iter().take(DECK_DEPTH).collect();
        let changed = {
            let mut b = built.borrow_mut();
            b.retain(|(id, n)| want.contains(id) && ui.contains(*n));
            for id in &want {
                if !b.iter().any(|(k, _)| k == id) {
                    // Thrown left or right, whichever way words read.
                    let card = ui.add_box(deck, style! { position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; box-sizing: border-box; border-radius: 14px; overflow: hidden; });
                    ui.token_style(card, &[("background", crate::environment::Token::Raised), ("color", crate::environment::Token::Text)]);
                    ui.update_style(card, |s| s.unmirrored = true);
                    build(ui, card, id);
                    ui.set_semantics(card, Semantics::new(Role::ListItem));
                    ui.combine_accessibility(card);
                    ui.set_transform3d(card, Transform3d { shadow: true, scale: 0.9, ..Transform3d::default() });
                    b.push((id.clone(), card));
                }
            }
            // In the state's order.
            b.sort_by_key(|(id, _)| want.iter().position(|w| w == id));
            let now: Vec<NodeId> = b.iter().map(|&(_, n)| n).collect();
            let changed = now != stacked;
            stacked = now;
            changed
        };
        if changed {
            let b = built.borrow();
            let n = b.len();
            // Each to the front of the deck's children, top card first: the
            // deepest ends up first, the top card last of them, and a card
            // flying off after it, over everything.
            for &(_, card) in b.iter() {
                ui.move_child(deck, card, 0);
            }
            for (k, &(_, card)) in b.iter().enumerate() {
                // Those under the top one smaller and lower.
                ui.spring_to(card, Property::Top, k as f32 * 10.0, Spring::snappy());
                if let Some(t) = ui.transform3d(card) {
                    let scale = 1.0 - k as f32 * 0.05;
                    if (t.scale - scale).abs() > 1e-4 {
                        ui.set_transform3d(card, Transform3d { scale, ..t });
                    }
                }
                ui.semantics_mut(card).hidden = k > 0;
                ui.semantics_mut(card).position = Some((k + 1, n));
            }
        }
        // The top card offers the swipes to assistive technology.
        let top = built.borrow().first().map(|&(_, n)| n);
        if top != offered {
            offered = top;
            if let Some(t) = top {
                let f = fly.clone();
                input.on_accessibility_action(ui, t, &["Swipe left", "Swipe right"], move |s, ui, a| {
                    f(s, ui, if a == "Swipe right" { SwipeDirection::Right } else { SwipeDirection::Left });
                });
            }
        }
        true
    });
    CardDeck { deck }
}

/// A cube of faces turned to the one `selected` names, about its vertical
/// axis: each face a side of the cube, the turn sprung (it can be sent
/// on before it arrives). The arrow keys turn it a face at a time;
/// assistive technology reads the face showing, "2 of 4".
pub struct Cube {
    pub cube: NodeId,
    pub faces: Vec<NodeId>,
}

/// A cube under `parent` (give it a size) of `faces` faces, each filled by
/// `fill` (given its index), turned to `selected`.
#[allow(clippy::too_many_arguments)]
pub fn cube<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    faces: usize,
    selected: Binding<S, usize>,
    fill: impl Fn(&mut Ui, NodeId, usize),
) -> Cube {
    let n = faces.max(1);
    let cube = ui.add_box(parent, style! { position: relative; });
    ui.set_semantics(cube, Semantics::new(Role::Group).label(label).tab_index(0));
    ui.focus_visible_style(cube, "box-shadow: 0 0 0 2px var(--focus)");
    let face_nodes: Vec<NodeId> = (0..n)
        .map(|k| {
            let f = ui.add_box(cube, style! { position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; box-sizing: border-box; border-radius: 10px; overflow: hidden; });
            ui.token_style(f, &[("background", crate::environment::Token::Raised), ("color", crate::environment::Token::Text)]);
            fill(ui, f, k);
            ui.set_semantics(f, Semantics::new(Role::Group).label(format!("{} of {n}", k + 1)));
            f
        })
        .collect();
    // What turns: an angle, on a node of its own that is never drawn.
    let driver = ui.add_box(cube, style! { display: none; });
    let step = std::f32::consts::TAU / n as f32;
    ui.set_transform3d(
        driver,
        Transform3d {
            rotate_y: -(selected.get(state).min(n - 1) as f32) * step,
            ..Transform3d::default()
        },
    );
    let sel = selected.clone();
    input.on_key(cube, move |s, _, key, _, _| {
        let k = sel.get(s);
        let to = match key {
            "ArrowRight" => (k + 1) % n,
            "ArrowLeft" => (k + n - 1) % n,
            _ => return false,
        };
        sel.set(s, to);
        true
    });
    let faces2 = face_nodes.clone();
    let mut aimed: Option<usize> = None;
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(cube) {
            return false;
        }
        let want = selected.get(s).min(n - 1);
        if aimed != Some(want) {
            // The nearest way round to it.
            let now = ui.transform3d(driver).map_or(0.0, |t| t.rotate_y);
            let mut target = -(want as f32) * step;
            while target - now > std::f32::consts::PI {
                target -= std::f32::consts::TAU;
            }
            while now - target > std::f32::consts::PI {
                target += std::f32::consts::TAU;
            }
            ui.spring_to(
                driver,
                Property::RotateY,
                target,
                Spring::new(140.0, 20.0, 1.0),
            );
            aimed = Some(want);
        }
        // Each face where the angle puts it round the cube's middle.
        let angle = ui.transform3d(driver).map_or(0.0, |t| t.rotate_y);
        let r = ui.rect(cube);
        // From the middle to a face: the apothem of the cube's polygon.
        let d = r.width / 2.0 / (std::f32::consts::PI / n as f32).tan().max(1e-3);
        for (k, &f) in faces2.iter().enumerate() {
            let a = angle + k as f32 * step;
            ui.set_transform3d(
                f,
                Transform3d {
                    rotate_y: a,
                    translate_x: d * a.sin(),
                    depth: d * (a.cos() - 1.0),
                    perspective: r.width.max(1.0) * 2.5,
                    hide_backface: true,
                    shade: true,
                    ..Transform3d::default()
                },
            );
            ui.semantics_mut(f).hidden = k != want;
        }
        // Painted far faces first, so the nearest covers them as they turn.
        let mut by_depth: Vec<(f32, NodeId)> = faces2
            .iter()
            .enumerate()
            .map(|(k, &f)| ((angle + k as f32 * step).cos(), f))
            .collect();
        by_depth.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, &(_, f)) in by_depth.iter().enumerate() {
            if ui.children(cube).get(i) != Some(&f) {
                ui.move_child(cube, f, i);
            }
        }
        ui.semantics_mut(cube).value = Some(format!("{} of {n}", want + 1));
        true
    });
    Cube {
        cube,
        faces: face_nodes,
    }
}

/// A split-flap display: a character a cell, each cut across its middle,
/// whose top half falls over its hinge to show the next one, as on a
/// station's board or a flip clock. Made by [`split_flap`]; given what to
/// show with [`SplitFlap::set`].
pub struct SplitFlap {
    pub node: NodeId,
    cells: Vec<FlapCell>,
    shown: Vec<char>,
}

/// One character's halves: the new top and the old bottom stay still; the
/// old top falls away over the middle, then the new bottom falls into place.
struct FlapCell {
    top: NodeId,
    bottom: NodeId,
    falling: NodeId,
    landing: NodeId,
}

/// A split-flap display of `cells` characters, each `width` × `height`,
/// under `parent`; `label` names it for assistive technology, which hears
/// what it shows as its value (the halves are hidden from it).
pub fn split_flap(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    cells: usize,
    width: f32,
    height: f32,
) -> SplitFlap {
    use crate::environment::Token;
    let node = ui.add_box(parent, style! { display: flex; gap: 4px; flex-shrink: 0; });
    let mut sem = Semantics::new(Role::Status).label(label);
    sem.live = true;
    ui.set_semantics(node, sem);
    let half = height / 2.0;
    let mut out = vec![];
    for _ in 0..cells {
        let cell = ui.add_box(
            node,
            style! { position: relative; border-radius: 6px; overflow: hidden; flex-shrink: 0; },
        );
        ui.update_style(cell, |s| {
            s.width = crate::Length::Px(width);
            s.height = crate::Length::Px(height);
        });
        // A half: a box as wide as the cell and half as tall, showing the
        // top or the bottom of a character as tall as the cell.
        let mut half_box = |lower: bool| {
            let h = ui.add_box(
                cell,
                style! { position: absolute; left: 0px; overflow: hidden; },
            );
            ui.token_style(h, &[("background", Token::Raised), ("color", Token::Text)]);
            ui.update_style(h, |s| {
                s.width = crate::Length::Px(width);
                s.height = crate::Length::Px(half);
                s.top = crate::Length::Px(if lower { half } else { 0.0 });
            });
            let glyph = ui.add_box(h, style! { position: absolute; left: 0px; display: flex; align-items: center; justify-content: center; font-weight: bold; });
            ui.update_style(glyph, |s| {
                s.width = crate::Length::Px(width);
                s.height = crate::Length::Px(height);
                s.top = crate::Length::Px(if lower { -half } else { 0.0 });
                s.font_size = height * 0.62;
            });
            ui.add_text(glyph, " ");
            ui.semantics_mut(h).hidden = true;
            h
        };
        let top = half_box(false);
        let bottom = half_box(true);
        let falling = half_box(false);
        let landing = half_box(true);
        // The seam.
        let seam = ui.add_box(
            cell,
            style! { position: absolute; left: 0px; height: 1px; background: rgba(0,0,0,0.45); },
        );
        ui.update_style(seam, |s| {
            s.width = crate::Length::Px(width);
            s.top = crate::Length::Px(half - 0.5);
        });
        // The falling half turns on its lower edge, the landing one on its
        // upper; both darken as they turn from the light.
        let hinge = |origin_y: f32, rotate_x: f32| Transform3d {
            origin: (0.5, origin_y),
            rotate_x,
            perspective: height * 6.0,
            shade: true,
            ..Transform3d::default()
        };
        ui.set_transform3d(falling, hinge(1.0, -FLAT));
        ui.set_transform3d(landing, hinge(0.0, 0.0));
        out.push(FlapCell {
            top,
            bottom,
            falling,
            landing,
        });
    }
    SplitFlap {
        node,
        cells: out,
        shown: vec![' '; cells],
    }
}

/// A quarter turn, a little short of edge-on so the box stays drawable.
const FLAT: f32 = std::f32::consts::FRAC_PI_2 * 0.999;

impl SplitFlap {
    /// Shows `text` (padded or cut to the cells): each cell whose character
    /// changes flips, the cells one after another, left to right.
    pub fn set(&mut self, ui: &mut Ui, text: &str) {
        use crate::animation::{Animation, Value};
        use threers_math::easing::Easing;
        let want: Vec<char> = text
            .chars()
            .chain(std::iter::repeat(' '))
            .take(self.cells.len())
            .collect();
        if want == self.shown {
            return;
        }
        ui.semantics_mut(self.node).value = Some(text.trim().to_string());
        let glyph = |ui: &Ui, half: NodeId| ui.children(ui.children(half)[0])[0];
        let fall = 0.16;
        let mut order = 0.0;
        for (i, cell) in self.cells.iter().enumerate() {
            let (old, new) = (self.shown[i].to_string(), want[i].to_string());
            if old == new {
                continue;
            }
            for (half, s) in [
                (cell.top, &new),
                (cell.bottom, &old),
                (cell.falling, &old),
                (cell.landing, &new),
            ] {
                let g = glyph(ui, half);
                ui.set_text(g, s.as_str());
            }
            if ui.reduce_motion() {
                for (n, angle) in [(cell.falling, -FLAT), (cell.landing, 0.0)] {
                    let t = ui.transform3d(n).unwrap_or_default();
                    ui.set_transform3d(
                        n,
                        Transform3d {
                            rotate_x: angle,
                            ..t
                        },
                    );
                }
                continue;
            }
            let delay = order * 0.04;
            order += 1.0;
            let mut down = Animation::new(
                Property::RotateX,
                Value::Number(0.0),
                Value::Number(-FLAT),
                fall,
            )
            .easing(Easing::QuadIn);
            down.delay = delay;
            ui.animate(cell.falling, down);
            let mut land = Animation::new(
                Property::RotateX,
                Value::Number(FLAT),
                Value::Number(0.0),
                fall * 1.2,
            )
            .easing(Easing::BounceOut);
            land.delay = delay + fall;
            ui.animate(cell.landing, land);
        }
        self.shown = want;
    }

    /// What it shows (or is turning to).
    pub fn text(&self) -> String {
        self.shown.iter().collect()
    }
}

#[cfg(test)]
mod split_flap_tests {
    use super::*;
    use crate::FixedWidthText;

    #[test]
    fn a_changed_character_falls_and_lands() {
        let mut ui = Ui::new();
        let root = ui.root();
        let mut board = split_flap(&mut ui, root, "Departures", 3, 40.0, 60.0);
        board.set(&mut ui, "AB");
        ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
        assert_eq!(board.text(), "AB ");
        assert_eq!(
            ui.semantics(board.node).and_then(|s| s.value.as_deref()),
            Some("AB")
        );
        for _ in 0..60 {
            ui.step(1.0 / 60.0);
        }
        // Mid-flip: the old top half on its way down, the new bottom not
        // yet down.
        board.set(&mut ui, "AC");
        let c = &board.cells[1];
        for _ in 0..6 {
            ui.step(1.0 / 60.0);
        }
        let falling = ui.transform3d(c.falling).unwrap().rotate_x;
        let landing = ui.transform3d(c.landing).unwrap().rotate_x;
        assert!(falling < -0.2 && falling > -FLAT, "falling: {falling}");
        assert!((landing - FLAT).abs() < 1e-3, "waiting to land: {landing}");
        // The first cell kept its character, and did not move.
        assert!((ui.transform3d(board.cells[0].falling).unwrap().rotate_x + FLAT).abs() < 1e-3);
        for _ in 0..60 {
            ui.step(1.0 / 60.0);
        }
        assert!(
            ui.transform3d(c.landing).unwrap().rotate_x.abs() < 1e-3,
            "landed"
        );
        // What each half shows: the new top and, landed, the new bottom.
        let text = |half: NodeId| {
            ui.text_lines_of(ui.children(ui.children(half)[0])[0])
                .concat()
        };
        assert_eq!(
            (text(c.top), text(c.landing)),
            ("C".to_string(), "C".to_string())
        );
    }
}
