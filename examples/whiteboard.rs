//! A whiteboard: shapes that look drawn by hand, arrows that stay attached to
//! what they point at, labels inside shapes, undo, and a board that saves as
//! text and exports as a PNG carrying its own scene.
//!
//! ```text
//! cargo run --release --features ui,font --example whiteboard                      # whiteboard.board, or a demo board
//! cargo run --release --features ui,font --example whiteboard -- my.board          # a board (or a PNG this exported)
//! cargo run --release --features ui,font --example whiteboard -- --export out.png  # the demo board to a PNG (or .svg, .pdf), no window
//! cargo run --release --features ui,font --example whiteboard -- --snapshot out.png # what the window draws, no window
//! cargo run --release --features ui,font --example whiteboard -- --frames 120      # run and quit
//! cargo run --release --features ui,font --example whiteboard -- --font my.ttf     # a font of your own, in the Font row
//! ```
//!
//! Everything is 2D on the [`Overlay`]; the 3D scene is empty. The board
//! itself is in `whiteboard_app.inc`, which the browser build
//! (`web/whiteboard/build.sh`) includes as it is; `tests/whiteboard.rs`
//! drives it with input (`cargo test --features ui,font --test whiteboard`), and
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
//! order). Double-click a shape, arrow or line to label it; `Enter` labels
//! the selection.
//! A selected arrow or line bends from the dot at each stretch's middle;
//! two clicks on a bend take it out; the style panel picks its arrowheads,
//! and Elbow routes it in right angles from side to side of its shapes.
//! `⌘Z`/`⌘⇧Z` undo and redo, `⌘D` duplicate, `⌘A` select all, `[`/`]` to the
//! back or front, `Delete` removes, arrows nudge, the wheel pans, a pinch or
//! `⌘=`/`⌘-` zooms, `⌘0` resets it, `⌘S` saves and `⌘E` exports a PNG beside
//! the board. Text is edited as threers-ui edits a field ([`TextField`]
//! and, on a touch screen, [`TouchSelection`]): click or tap to place the
//! caret, drag to select, two clicks a word and three a line, the
//! platform's shortcuts (words, lines, undo), and cut, copy and paste — by
//! the keys, or on a finger from iOS's edit menu with the selection's
//! handles. Build with `clipboard` for the system's clipboard. The menu (top-left) saves and exports PNG, SVG and PDF, each
//! carrying the board so it opens again. In a window narrower than 760
//! points or shorter than 660 (a phone), the tools go along the bottom and
//! the style panel opens from a button.

use threers::sketch::{sketch, Cursor, Frame, Modifiers, SketchEvent, SketchOptions};

include!("whiteboard_app.inc");

/// The board's serif, mono and hand fonts from the system's own, where it
/// has them (macOS, Linux's DejaVu, Windows); texts in a family not found
/// stay in sans.
fn system_faces(app: &mut App) {
    let read = |path: &str| std::fs::read(path).ok();
    // Each family's files, in order of preference: regular, bold, italic,
    // bold italic (a missing style is made up from the regular).
    let candidates: [(Family, &[[&str; 4]]); 3] = [
        (
            Family::Serif,
            &[
                [
                    "/System/Library/Fonts/Supplemental/Georgia.ttf",
                    "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
                    "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
                    "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
                ],
                [
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
                ],
                [
                    "C:\\Windows\\Fonts\\georgia.ttf",
                    "C:\\Windows\\Fonts\\georgiab.ttf",
                    "C:\\Windows\\Fonts\\georgiai.ttf",
                    "C:\\Windows\\Fonts\\georgiaz.ttf",
                ],
            ],
        ),
        (
            Family::Mono,
            &[
                [
                    "/System/Library/Fonts/Supplemental/Courier New.ttf",
                    "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                    "/System/Library/Fonts/Supplemental/Courier New Italic.ttf",
                    "/System/Library/Fonts/Supplemental/Courier New Bold Italic.ttf",
                ],
                [
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-BoldOblique.ttf",
                ],
                [
                    "C:\\Windows\\Fonts\\cour.ttf",
                    "C:\\Windows\\Fonts\\courbd.ttf",
                    "C:\\Windows\\Fonts\\couri.ttf",
                    "C:\\Windows\\Fonts\\courbi.ttf",
                ],
            ],
        ),
        (
            Family::Hand,
            &[
                ["/System/Library/Fonts/Noteworthy.ttc", "", "", ""],
                [
                    "C:\\Windows\\Fonts\\segoepr.ttf",
                    "C:\\Windows\\Fonts\\segoeprb.ttf",
                    "",
                    "",
                ],
            ],
        ),
    ];
    for (family, sets) in candidates {
        let font = sets.iter().find_map(|files| {
            let upright = read(files[0])?;
            let [bold, italic, both] = [1, 2, 3].map(|i| read(files[i]));
            threers::captions::CaptionFont::from_family_files(
                &upright,
                bold.as_deref(),
                italic.as_deref(),
                both.as_deref(),
            )
            .ok()
        });
        if let Some(font) = font {
            app.set_face(family, font);
        }
    }
}

/// Katagami's five and its CJK companions where they are installed (its
/// variable `.ttf`s, in the usual font folders): set in them, and carried by
/// the exports (they are open-licence).
fn katagami_faces(app: &mut App) {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let dirs = [
        format!("{home}/Library/Fonts"),
        "/Library/Fonts".into(),
        format!("{home}/.local/share/fonts"),
        format!("{home}/.fonts"),
        "/usr/share/fonts/truetype/katagami".into(),
        "/usr/local/share/fonts".into(),
        "C:\\Windows\\Fonts".into(),
        format!("{home}\\AppData\\Local\\Microsoft\\Windows\\Fonts"),
    ];
    let find = |file: &str| {
        dirs.iter().find_map(|d| {
            [format!("{file}[wght].ttf"), format!("{file}.ttf")]
                .iter()
                .find_map(|name| std::fs::read(std::path::Path::new(d).join(name)).ok())
        })
    };
    // Its CJK companions, which every family falls back to.
    for (cjk, file) in [
        (Cjk::Sc, "KatagamiCJKSC"),
        (Cjk::Tc, "KatagamiCJKTC"),
        (Cjk::Jp, "KatagamiCJKJP"),
        (Cjk::Kr, "KatagamiCJKKR"),
    ] {
        if let Some(bytes) = find(file)
            && let Err(e) = app.set_cjk(cjk, &bytes)
        {
            eprintln!("{file}: {e}");
        }
    }
    for (family, file) in [
        (Family::KatagamiSans, "KatagamiSans"),
        (Family::KatagamiRound, "KatagamiRound"),
        (Family::KatagamiText, "KatagamiText"),
        (Family::KatagamiSerif, "KatagamiSerif"),
        (Family::KatagamiMono, "KatagamiMono"),
    ] {
        if let Some(upright) = find(file) {
            let italic = find(&format!("{file}-Italic"));
            if let Err(e) = app.set_face_files(family, &upright, italic.as_deref()) {
                eprintln!("{file}: {e}");
            }
        }
    }
}

/// The system's Helvetica, Times and Courier New, for PDFs to carry in place
/// of the standard fonts a reader may lack (bold and italic included), where
/// their licences allow: each face of its collection as a font of its own.
fn standard_faces(app: &mut App) {
    use threers::font::subset::instance_subset_face;
    let collections = [
        ("/System/Library/Fonts/Helvetica.ttc", 1),
        ("/System/Library/Fonts/Times.ttc", 5),
    ];
    for (path, first) in collections {
        let Ok(ttc) = std::fs::read(path) else {
            continue;
        };
        for face in 0..4 {
            if let Ok(font) = instance_subset_face(&ttc, face, &[], None) {
                app.set_standard_face(first + face as usize, &font);
            }
        }
    }
    // Courier's own collection says nothing of its licence; Courier New does.
    let courier = [
        "Courier New.ttf",
        "Courier New Bold.ttf",
        "Courier New Italic.ttf",
        "Courier New Bold Italic.ttf",
    ];
    for (i, name) in courier.iter().enumerate() {
        if let Ok(font) = std::fs::read(format!("/System/Library/Fonts/Supplemental/{name}")) {
            app.set_standard_face(9 + i, &font);
        }
    }
}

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
        SketchEvent::Press {
            x,
            y,
            clicks,
            modifiers,
        } => Input::Press {
            x: *x,
            y: *y,
            clicks: *clicks,
            mods: mods(modifiers),
        },
        SketchEvent::Move { x, y } => Input::Move { x: *x, y: *y },
        SketchEvent::Release { x, y } => Input::Release { x: *x, y: *y },
        SketchEvent::Key {
            key,
            text,
            modifiers,
            ..
        } => Input::Key {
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
        let bytes = match out
            .rsplit_once('.')
            .map(|(_, e)| e.to_lowercase())
            .as_deref()
        {
            Some("svg") => app.render_svg().map(String::into_bytes),
            Some("pdf") => app.render_pdf(),
            _ => app.render_png(),
        };
        std::fs::write(&out, bytes.unwrap()).expect("write the export");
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
        app.selected = app
            .elements
            .iter()
            .filter(|e| e.kind == Kind::Diamond)
            .map(|e| e.id)
            .collect();
        let mut ov = Overlay::new(app.size.0, app.size.1);
        ov.no_stroke();
        ov.fill(color(PAPER));
        ov.rect(0.0, 0.0, app.size.0 as f32, app.size.1 as f32);
        app.draw(&mut ov);
        std::fs::write(&out, encode_png(app.size.0, app.size.1, ov.pixels()))
            .expect("write the PNG");
        println!("wrote {out}");
        return;
    }
    let frame_limit: Option<u64> = value("--frames").and_then(|v| v.parse().ok());
    let path = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--")))
        .map_or("whiteboard.board".to_string(), |(_, a)| a.clone());

    // Copy and paste in text with other apps, where the clipboard feature
    // is on; else between the board's own texts.
    #[cfg(feature = "clipboard")]
    if let Err(e) = threers::ui::system_clipboard::install() {
        eprintln!("{e}; copying and pasting within the board only");
    }
    let mut app = App::new(&path, clock_seed());
    system_faces(&mut app);
    katagami_faces(&mut app);
    standard_faces(&mut app);
    // Fonts of your own: `--font path.ttf`, as many as you like.
    for (i, arg) in args.iter().enumerate() {
        if arg != "--font" {
            continue;
        }
        let Some(file) = args.get(i + 1) else {
            continue;
        };
        let name = std::path::Path::new(file)
            .file_stem()
            .map_or(file.clone(), |s| s.to_string_lossy().into_owned());
        match std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| app.add_font(&name, &bytes, false))
        {
            Ok(family) => println!("font {} from {file}", family.label()),
            Err(e) => eprintln!("{file}: {e}"),
        }
    }
    // The window's background is set once; the board's paper follows the theme.
    app.paints_paper = true;
    match std::fs::read(&path)
        .ok()
        .map(|bytes| load_bytes(&path, &bytes))
    {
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
                app.system_dark = f.dark_appearance;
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
                // A file dropped on the window: a board opens, a picture goes
                // where the pointer is.
                for event in f.events {
                    if let SketchEvent::DropFile(path) = event {
                        let name = path
                            .file_name()
                            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                        let result = std::fs::read(path)
                            .map_err(|e| e.to_string())
                            .and_then(|bytes| app.drop_file(&name, &bytes, app.pointer));
                        if let Err(e) = result {
                            app.say(format!("{name}: {e}"));
                        }
                    }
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
