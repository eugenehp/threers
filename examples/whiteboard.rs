//! A whiteboard: shapes that look drawn by hand, arrows that stay attached to
//! what they point at, labels inside shapes, undo, and a board that saves as
//! text and exports as a PNG carrying its own scene.
//!
//! ```text
//! cargo run --release --example whiteboard                      # whiteboard.board, or a demo board
//! cargo run --release --example whiteboard -- my.board          # a board (or a PNG this exported)
//! cargo run --release --example whiteboard -- --export out.png  # the demo board to a PNG, no window
//! cargo run --release --example whiteboard -- --snapshot out.png # what the window draws, no window
//! cargo run --release --example whiteboard -- --frames 120      # run and quit
//! ```
//!
//! Everything is 2D on the [`Overlay`]; the 3D scene is empty. The board
//! itself is in `whiteboard_app.inc`, which the browser build
//! (`web/whiteboard/build.sh`) includes as it is; `tests/whiteboard.rs`
//! drives it with input (`cargo test --test whiteboard`), and
//! `scripts/whiteboard-browser-test.py` drives the browser build in Chrome.
//! How it fits together:
//!
//! | | |
//! |---|---|
//! | the board | a flat list of [`Element`]s, each with a `version` bumped on every change. Order is z-order; a group of things is not a tree. Deleting sets a flag and keeps the element, so an undo or a merge still knows it was there |
//! | the hand-drawn look | every element carries a `seed`, and its strokes are generated from it: each line is a slightly bowed curve drawn twice with its ends wandering, an ellipse overshoots where it closes, fills are rough hatch lines. Same seed, same wobble — every frame, after a reload, and in the export |
//! | two caches | the generated geometry, in the element's own coordinates and keyed on what changes its shape (not where it is), and the element painted once at the current zoom, so a frame is mostly copying finished pixels and dragging a shape regenerates nothing |
//! | bindings | an arrow records which shape each end is attached to; a layout pass after every change puts its ends back on the shapes' outlines. Text in a shape records its container and is centred the same way |
//! | hit testing | geometric, not by colour: distance to the outline, or inside when the shape is filled or labelled |
//! | undo | a snapshot of the list at each finished gesture |
//! | files | a line per element, as text. A PNG export carries that text in an `iTXt` chunk, so an exported picture opens again as an editable board |
//!
//! Keys: `V` select, `R` rectangle, `D` diamond, `O` ellipse, `A` arrow,
//! `L` line, `P` pencil, `T` text, `H` pan (or the number keys in that
//! order). Double-click a shape to label it; `Enter` labels the selection.
//! `⌘Z`/`⌘⇧Z` undo and redo, `⌘D` duplicate, `⌘A` select all, `[`/`]` to the
//! back or front, `Delete` removes, arrows nudge, the wheel pans, a pinch or
//! `⌘=`/`⌘-` zooms, `⌘0` resets it, `⌘S` saves and `⌘E` exports a PNG beside
//! the board.

use threers::sketch::{sketch, Cursor, Frame, Modifiers, SketchEvent, SketchOptions};

include!("whiteboard_app.inc");

/// Wall-clock nanoseconds, to seed new elements' wobble.
fn clock_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Write what the board saved or exported, next to where it was asked to be.
fn write_outbox(app: &mut App) {
    for (name, bytes) in std::mem::take(&mut app.outbox) {
        let message = match std::fs::write(&name, bytes) {
            Ok(()) => format!("saved {name}"),
            Err(e) => format!("could not save {name}: {e}"),
        };
        println!("{message}");
        app.say(message);
    }
}

fn input(event: &SketchEvent) -> Option<Input> {
    let mods = |m: &Modifiers| Mods {
        shift: m.shift,
        control: m.control,
        alt: m.alt,
        meta: m.meta,
    };
    Some(match event {
        SketchEvent::Press { x, y, clicks, modifiers } => Input::Press {
            x: *x,
            y: *y,
            clicks: *clicks,
            mods: mods(modifiers),
        },
        SketchEvent::Move { x, y } => Input::Move { x: *x, y: *y },
        SketchEvent::Release { x, y } => Input::Release { x: *x, y: *y },
        SketchEvent::Key { key, text, modifiers, .. } => Input::Key {
            key: key.clone(),
            text: text.clone(),
            mods: mods(modifiers),
        },
        SketchEvent::Wheel { dx, dy, .. } => Input::Wheel { dx: *dx, dy: *dy },
        SketchEvent::Pinch { scale, x, y, .. } => Input::Pinch {
            scale: *scale,
            x: *x,
            y: *y,
        },
        _ => return None,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|a| a == name);
    let value = |name: &str| flag(name).and_then(|i| args.get(i + 1)).cloned();
    if let Some(out) = value("--export") {
        let mut app = App::new(&out, clock_seed());
        app.demo();
        std::fs::write(&out, app.render_png().unwrap()).expect("write the PNG");
        println!("wrote {out}");
        return;
    }
    if let Some(out) = value("--snapshot") {
        // The window's drawing, toolbar and all, at 2x with the demo selected.
        let mut app = App::new(&out, clock_seed());
        app.demo();
        app.view.sf = 2.0;
        app.size = (2400, 1600);
        app.centre_on_content();
        app.selected = app.elements.iter().filter(|e| e.kind == Kind::Diamond).map(|e| e.id).collect();
        let mut ov = Overlay::new(app.size.0, app.size.1);
        ov.no_stroke();
        ov.fill(color(PAPER));
        ov.rect(0.0, 0.0, app.size.0 as f32, app.size.1 as f32);
        app.draw(&mut ov);
        std::fs::write(&out, encode_png(app.size.0, app.size.1, ov.pixels())).expect("write the PNG");
        println!("wrote {out}");
        return;
    }
    let frame_limit: Option<u64> = value("--frames").and_then(|v| v.parse().ok());
    let path = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--")))
        .map_or("whiteboard.board".to_string(), |(_, a)| a.clone());

    let mut app = App::new(&path, clock_seed());
    match std::fs::read(&path).ok().map(|bytes| load_bytes(&path, &bytes)) {
        Some(Ok(elements)) => app.set_elements(elements),
        Some(Err(e)) => {
            eprintln!("{path}: {e}; starting from the demo board");
            app.demo();
        }
        None => app.demo(),
    }

    sketch(
        SketchOptions::new("threers — whiteboard")
            .size(1200, 800)
            .background(color(PAPER))
            .on_demand(frame_limit.is_none()),
        move |s| {
            app.view.sf = s.scale_factor;
            app.size = (s.width, s.height);
            move |f: &mut Frame| {
                app.view.sf = f.scale_factor;
                app.size = (f.width, f.height);
                app.now = f.elapsed;
                if !app.centred {
                    app.centre_on_content();
                    app.centred = true;
                }
                if f.pointer_inside {
                    app.pointer = f.pointer;
                }
                for event in f.events.iter().filter_map(input) {
                    app.event(&event);
                }
                write_outbox(&mut app);
                f.cursor = match app.cursor() {
                    Pointer::Default => Cursor::Default,
                    Pointer::Text => Cursor::Text,
                    Pointer::Hand => Cursor::Pointer,
                };
                app.draw(f.overlay);
                f.redraw_after = app.redraw_after();
                if frame_limit.is_some_and(|limit| f.frame >= limit) {
                    f.exit = true;
                }
            }
        },
    );
}
