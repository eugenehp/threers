//! A level editor inside a [`threers-ecs`](threers_ecs) game.
//!
//! Add [`EditorPlugin`] and press F1: the game pauses, and the level can be
//! edited where it runs, with the game's own systems, assets and look.
//!
//! | Key | Does |
//! |---|---|
//! | F1 | Edit, or go back to playing |
//! | Click | Select what is under the pointer; drag a gizmo handle to change it |
//! | W, E, R | Move, rotate, scale |
//! | G | Snap on or off |
//! | Tab, Shift+Tab | Select the next or previous entity in the hierarchy |
//! | `[`, `]` | Choose a field of the selection's components |
//! | `-`, `=` | Lower or raise it by a tenth (Shift: by one); a yes/no field flips |
//! | Delete | Delete the selection and everything under it |
//! | Ctrl+D | Duplicate the selection beside itself |
//! | Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Undo, redo |
//! | Ctrl+S, Ctrl+O | Save the level to the editor's path, load it back |
//! | Escape | Select nothing |
//!
//! The hierarchy lists named nodes and entities with registered components;
//! the inspector shows registered components by field (see
//! [`threers_ecs::registry`]). Saving is [`World::save`], so what a save holds
//! is what that holds: transforms and registered components, with the level
//! built by code first.
//!
//! ```no_run
//! use threers_ecs::prelude::*;
//! use threers_editor::EditorPlugin;
//!
//! let mut app = App::new();
//! app.plugin(EditorPlugin::new("levels/first.json"));
//! threers_ecs::window::run(app, WindowOptions::new("my game"));
//! ```
//!
//! The parts are usable alone: [`history`] for undoable edits in a tool of
//! your own, [`gizmo`] for the arithmetic of dragging handles.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod editor;
pub mod gizmo;
pub mod history;

pub use editor::{apply, redo, undo};
pub use editor::{editor_step, fields, hierarchy, Editor, EditorPlugin, Mode};
pub use history::{Edit, History, Pose};
