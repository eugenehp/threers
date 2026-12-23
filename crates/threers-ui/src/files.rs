//! A place to drop files on, or to browse for them: a dashed box that
//! lights up while files are dragged over it, takes those it accepts when
//! they are dropped, says how many it turned away, and has a "Browse…"
//! button that asks the host for its file dialog
//! ([`Input::request_files`]). From the keyboard, the box is a button:
//! Enter or Space browses.
//!
//! The host tells the UI what the platform does: files dragged over
//! ([`Input::set_files_over`]), dropped ([`Input::drop_files`]), picked
//! ([`Input::deliver_files`]). In a browser, `web_files::pick_files`
//! (wasm32) opens the page's own file dialog.
//!
//! ```
//! use threers_ui::files::drop_zone;
//! use threers_ui::input::{DroppedFile, Input};
//! use threers_ui::{FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Vec<String>> = Input::new();
//! let mut got = vec![];
//! let root = ui.root();
//! let z = drop_zone(&mut ui, &mut input, root, "Photos", vec!["image/*".into()], true,
//!     |got: &mut Vec<String>, _, files| got.extend(files.iter().map(|f| f.name.clone())));
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! let files = [DroppedFile::new("cat.png", 10, "image/png"), DroppedFile::new("notes.txt", 5, "text/plain")];
//! input.drop_files(&mut ui, &mut got, 20.0, 20.0, &files);
//! assert_eq!(got, ["cat.png"]);
//! // Browse: the host is asked for its dialog.
//! let b = ui.rect(z.browse);
//! input.click(&mut ui, &mut got, b.x + b.width / 2.0, b.y + b.height / 2.0);
//! assert_eq!(input.take_file_requests()[0].accept, ["image/*"]);
//! ```

use std::cell::Cell;
use std::rc::Rc;

use crate::environment::Token;
use crate::input::{DroppedFile, Input};
use crate::tree::{NodeId, Ui};
use crate::{style, Role, Semantics};

/// A drop zone's nodes.
#[derive(Debug, Clone, Copy)]
pub struct DropZone {
    /// The box files are dropped on.
    pub zone: NodeId,
    /// Its "Browse…" button.
    pub browse: NodeId,
    /// What it says: what it takes, or how many it turned away.
    pub message: NodeId,
}

/// A drop zone under `parent` named `label`, taking files `accept` lists
/// (HTML's `accept`: `.png`, `image/png`, `image/*`; empty takes any), one
/// or (`multiple`) several, handed to `on_files`. See the
/// [module docs](self).
pub fn drop_zone<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    label: &str,
    accept: Vec<String>,
    multiple: bool,
    mut on_files: impl FnMut(&mut S, &mut Ui, &[DroppedFile]) + 'static,
) -> DropZone {
    let zone = ui.add_box(
        parent,
        style! { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; padding: 20px; border: 2px dashed; border-radius: 12px; min-height: 120px; cursor: pointer; },
    );
    ui.token_style(
        zone,
        &[("border-color", Token::Track), ("color", Token::Text)],
    );
    ui.focus_visible_style(zone, "box-shadow: 0 0 0 2px var(--focus)");
    let title = ui.add_box(zone, style! { font-weight: bold; font-size: 14px; });
    ui.add_text(title, label);
    let what = if accept.is_empty() {
        if multiple {
            "Drop files here".to_owned()
        } else {
            "Drop a file here".to_owned()
        }
    } else {
        format!("Drop {} here", accept.join(", "))
    };
    let message = ui.add_box(zone, style! { font-size: 12px; });
    ui.token_style(message, &[("color", Token::SecondaryText)]);
    let message_text = ui.add_text(message, what.clone());
    let browse = ui.add_box(
        zone,
        style! { padding: 5px 12px; border-radius: 6px; font-size: 13px; cursor: pointer; },
    );
    ui.token_style(browse, &[("background", Token::Raised)]);
    ui.hover_style(browse, "background: var(--hover)");
    ui.add_text(browse, "Browse…");
    ui.set_semantics(
        browse,
        Semantics::new(Role::Button).label(format!("Browse for {label}")),
    );
    let mut sem = Semantics::new(Role::Button)
        .label(label)
        .description(what.clone());
    sem.has_popup = Some(crate::a11y::Popup::Dialog);
    ui.set_semantics(zone, sem);
    // Dropped or picked: what it accepts, and as many as it takes.
    let turned_away = Rc::new(Cell::new(0usize));
    {
        let (accept, away) = (accept.clone(), turned_away.clone());
        input.on_drop_files(zone, move |s, ui, files, _, _| {
            let mut ok: Vec<DroppedFile> = files
                .iter()
                .filter(|f| f.accepted_by(&accept))
                .cloned()
                .collect();
            if !multiple {
                ok.truncate(1);
            }
            away.set(files.len() - ok.len());
            if !ok.is_empty() {
                on_files(s, ui, &ok);
            }
        });
    }
    // Browsing: asked for by a click (or Enter, Space) on the box or its
    // button; done after the event, with the input.
    let wanted = Rc::new(Cell::new(false));
    for n in [zone, browse] {
        let w = wanted.clone();
        input.on_click(n, move |_, _, cx| {
            w.set(true);
            cx.stop_propagation();
        });
    }
    let mut shown: Option<(bool, usize)> = None;
    input.on_after_dispatch(move |input, ui, _| {
        if !ui.contains(zone) {
            return false;
        }
        if wanted.take() {
            input.request_files(zone, accept.clone(), multiple);
        }
        // Lit while files are over it; a word for those turned away.
        let over = input.files_over(ui) == Some(zone);
        let now = (over, turned_away.get());
        if shown != Some(now) {
            if over {
                ui.token_style(
                    zone,
                    &[
                        ("border-color", Token::Accent),
                        ("background", Token::Hover),
                    ],
                );
            } else {
                ui.clear_token_style(zone, "background");
                ui.token_style(zone, &[("border-color", Token::Track)]);
            }
            let words = match now.1 {
                0 => what.clone(),
                1 => "1 file was not accepted".to_owned(),
                n => format!("{n} files were not accepted"),
            };
            ui.set_text(message_text, words.clone());
            if now.1 > 0 {
                ui.announce(words);
            }
            shown = Some(now);
        }
        true
    });
    DropZone {
        zone,
        browse,
        message,
    }
}
