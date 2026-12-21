# threers-editor

A level editor inside a [threers-ecs](../threers-ecs) game. Add the plugin and
press F1: the game pauses, and the level can be edited where it runs, with
the game's own systems, assets and look.

```rust,no_run
use threers_ecs::prelude::*;
use threers_editor::EditorPlugin;

let mut app = App::new();
app.plugin(EditorPlugin::new("levels/first.json"));
threers_ecs::window::run(app, WindowOptions::new("my game"));
```

| Key | Does |
|---|---|
| F1 | Edit, or go back to playing |
| Click | Select; drag a gizmo handle to change the selection |
| W, E, R | Move, rotate, scale |
| G | Snap on or off |
| Tab, Shift+Tab | Next or previous entity in the hierarchy |
| `[`, `]` | Choose a component field |
| `-`, `=` | Lower or raise it (Shift: ten times as much); a yes/no field flips |
| Delete, Ctrl+D | Delete, duplicate |
| Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Undo, redo |
| Ctrl+S, Ctrl+O | Save the level, load it back |

The hierarchy lists named nodes and entities with registered components; the
inspector edits registered components by field. Saves are `World::save`:
transforms and registered components, the level being built by code first.

`history` (undoable edits, deletes and duplicates that come back with their
whole subtree) and `gizmo` (where a pointer ray meets an axis, plane or
ring) can be used on their own.

Try it: `cargo run -p threers-editor --example editor`.

## Tests

- The gizmo's moves, turns, stretches and handle picks against points worked
  out by hand.
- 40 random histories of moves, field edits, renames, deletes, duplicates,
  undos and redos: every undo and redo gives back the world exactly as it was
  at that step, subtrees made again included.
- A session driven through `Input`: select by clicking, drag the X arrow 1.5
  units, edit a field, undo with Ctrl+Z, duplicate, delete, undo, save, load.

## Not yet

Text entry in the inspector (numbers step by keys), multi-select, dragging
in the hierarchy to reparent, and an asset browser.
