//! The editor driven as a host drives it: presses, moves, releases and keys
//! in screen pixels, then the tree and the drawing checked.

use super::*;
use crate::ui::{FixedWidthText, Ui};

const PLAIN: Mods = Mods {
    shift: false,
    ctrl: false,
    alt: false,
    meta: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    ctrl: false,
    alt: false,
    meta: false,
};
const CMD: Mods = Mods {
    shift: false,
    ctrl: false,
    alt: false,
    meta: true,
};

fn editor(json: &str) -> NodeEditor {
    let mut e = NodeEditor::load(json).unwrap();
    // Sized (which fits the view to the nodes), then canvas and screen made
    // the same: pan none, zoom one.
    e.resize(1400.0, 900.0);
    e.pan = [0.0, 0.0];
    e.zoom = 1.0;
    e
}

fn typed(e: &mut NodeEditor, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        e.key(&s, Some(&s), PLAIN);
    }
}

/// Drags from one screen point to another.
fn drag(e: &mut NodeEditor, from: [f32; 2], to: [f32; 2]) {
    e.pointer_down(from[0], from[1], 1, PLAIN);
    e.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    e.pointer_move(to[0], to[1]);
    e.pointer_up(to[0], to[1]);
}

const TWO: &str = r#"{"nodes": [
    {"id": "grid", "type": "MeshGrid", "inputs": {"Vertices X": 4, "Vertices Y": 4}},
    {"id": "up", "type": "SetPosition", "inputs": {"Offset": [0, 1, 0]}}
], "output": {"node": "up"}, "editor": {"grid": [0, 0], "up": [300, 0]}}"#;

#[test]
fn saves_and_loads_its_places_as_the_browser_editor_does() {
    let e = editor(TWO);
    assert_eq!(e.place("up"), [300.0, 0.0]);
    let again = NodeEditor::load(&e.save()).unwrap();
    assert_eq!(again.place("up"), [300.0, 0.0]);
    assert_eq!(again.modifier.tree.nodes, e.modifier.tree.nodes);
    // The places sit where the browser editor keeps them.
    let v = json::parse(&e.save()).unwrap();
    assert!(v.get("editor").and_then(|p| p.get("grid")).is_some());
}

#[test]
fn a_wire_dragged_from_an_output_to_an_input_links_them() {
    let mut e = editor(TWO);
    let from = e.output_at("grid", 0);
    let geometry = e
        .node_type(&e.current().nodes[1].clone())
        .inputs
        .iter()
        .position(|(n, _)| n == "Geometry")
        .unwrap();
    let to = e.input_at("up", geometry);
    drag(&mut e, from, to);
    assert_eq!(
        e.wires(),
        [Wire {
            from: ("grid".into(), 0),
            to: ("up".into(), geometry)
        }]
    );
    assert!(e.take_changed());
    let g = e.evaluate().unwrap();
    assert_eq!(g.mesh.unwrap().positions.len(), 16);
    // Taken off the input and let go on the canvas: gone.
    drag(&mut e, to, [700.0, 500.0]);
    assert!(e.wires().is_empty());
    // A wire back into its own source is refused.
    assert!(e.connect(("up", 0), ("grid", 0)).is_ok());
    assert!(e.connect(("grid", 0), ("up", geometry)).is_err(), "a cycle");
}

#[test]
fn join_geometry_takes_several_wires() {
    let mut e = editor(
        r#"{"nodes": [
            {"id": "a", "type": "MeshCube"}, {"id": "b", "type": "IcoSphere"}, {"id": "j", "type": "JoinGeometry"}
        ], "output": {"node": "j"}}"#,
    );
    e.connect(("a", 0), ("j", 0)).unwrap();
    e.connect(("b", 0), ("j", 0)).unwrap();
    assert_eq!(e.wires().len(), 2);
    assert!(
        matches!(e.current().nodes[2].inputs.get("Geometry"), Some(Input::Links(l)) if l.len() == 2)
    );
}

#[test]
fn the_palette_adds_a_node_where_it_opened() {
    let mut e = editor(TWO);
    e.pointer_move(500.0, 400.0);
    e.key("A", Some("A"), SHIFT);
    assert!(e.palette.is_some());
    typed(&mut e, "icosp");
    assert_eq!(e.palette_matches()[0].kind, "IcoSphere");
    e.key("Enter", None, PLAIN);
    let n = e.current().nodes.last().unwrap().clone();
    assert_eq!(n.kind, "IcoSphere");
    assert_eq!(e.place(&n.id), [500.0, 400.0]);
    assert!(e.selection.contains(&n.id));
    // A double click on the canvas opens it too.
    e.pointer_down(800.0, 700.0, 2, PLAIN);
    assert!(e.palette.is_some());
}

#[test]
fn values_are_typed_in_place() {
    let mut e = editor(TWO);
    // The Offset's value box: its input row, right half.
    let n = e.current().nodes[1].clone();
    let k = e
        .node_type(&n)
        .inputs
        .iter()
        .position(|(n, _)| n == "Offset")
        .unwrap();
    let row = e.input_at("up", k);
    e.pointer_down(row[0] + NODE_WIDTH * 0.8, row[1], 1, PLAIN);
    assert_eq!(
        e.editing.as_ref().map(|x| x.text.as_str()),
        Some("[0, 1, 0]")
    );
    for _ in 0..12 {
        e.key("Backspace", None, PLAIN);
    }
    typed(&mut e, "[0, 2.5, 0]");
    e.key("Enter", None, PLAIN);
    assert_eq!(
        e.current().nodes[1].inputs["Offset"],
        Input::Value(Value::Vector(Vector3::new(0.0, 2.5, 0.0)))
    );
    // `@name` makes the input a group input: a parameter.
    e.set_value("up", "Offset", "@Lift");
    assert_eq!(e.parameters(), [("Lift".to_string(), "—".to_string())]);
    // The parameter panel: a press on its row, then a value.
    let [w, _] = e.viewport;
    e.pointer_down(w - 50.0, PANEL_TITLE + PANEL_ROW * 0.5, 1, PLAIN);
    assert!(e.editing.as_ref().is_some_and(|x| x.node == PARAMETER));
    typed(&mut e, "[0, 4, 0]");
    e.key("Enter", None, PLAIN);
    assert_eq!(
        e.modifier.tree.group_inputs["Lift"],
        Value::Vector(Vector3::new(0.0, 4.0, 0.0))
    );
}

#[test]
fn delete_undo_redo() {
    let mut e = editor(TWO);
    e.connect(("grid", 0), ("up", 1)).unwrap();
    e.pointer_down(310.0, 10.0, 1, PLAIN);
    e.pointer_up(310.0, 10.0);
    assert_eq!(e.selection, ["up".to_string()].into());
    e.key("Backspace", None, PLAIN);
    assert_eq!(e.current().nodes.len(), 1);
    e.key("z", Some("z"), CMD);
    assert_eq!(e.current().nodes.len(), 2);
    assert_eq!(e.wires().len(), 1);
    e.key("z", Some("z"), Mods { shift: true, ..CMD });
    assert_eq!(e.current().nodes.len(), 1);
    // Moving undoes to where it started.
    e.key("z", Some("z"), CMD);
    drag(&mut e, [20.0, 10.0], [120.0, 60.0]);
    assert_eq!(e.place("grid"), [100.0, 50.0]);
    e.undo();
    assert_eq!(e.place("grid"), [0.0, 0.0]);
}

#[test]
fn copy_and_paste_keep_the_wires_between_them() {
    let mut e = editor(TWO);
    e.connect(("grid", 0), ("up", 1)).unwrap();
    e.selection = ["grid".to_string(), "up".to_string()].into();
    e.key("c", Some("c"), CMD);
    e.pointer_move(600.0, 400.0);
    e.key("v", Some("v"), CMD);
    assert_eq!(e.current().nodes.len(), 4);
    assert_eq!(e.wires().len(), 2, "the copy's wire, between the copies");
    let ids: Vec<String> = e.selection.iter().cloned().collect();
    assert!(!ids.contains(&"grid".to_string()));
    assert!(ids.iter().any(|id| e.place(id) == [600.0, 400.0]));
}

#[test]
fn groups_are_edited_where_they_are_called() {
    let mut e = editor(r#"{"nodes": [{"id": "g", "type": "Group"}], "output": {"node": "g"}}"#);
    e.selection = ["g".to_string()].into();
    e.key("Tab", None, PLAIN);
    assert_eq!(e.path, ["g_group"]);
    let id = e.add_node("MeshCube", [0.0, 0.0]);
    assert!(e.modifier.tree.groups["g_group"]
        .nodes
        .iter()
        .any(|n| n.id == id));
    assert!(
        e.modifier.tree.nodes.iter().all(|n| n.id != id),
        "not in the tree itself"
    );
    e.key("Tab", None, PLAIN);
    assert!(e.path.is_empty());
    // Saved, the group keeps its places.
    let again = NodeEditor::load(&e.save()).unwrap();
    assert!(again.places["g_group"].contains_key(&id));
}

#[test]
fn the_viewer_lists_the_geometry_and_times_show() {
    let mut e = editor(TWO);
    e.connect(("grid", 0), ("up", 1)).unwrap();
    e.evaluate().unwrap();
    e.set_viewer("grid", 0);
    let (cols, rows) = e.sheet().unwrap();
    assert_eq!(cols[..2], ["#", "position"]);
    assert!(
        cols.contains(&"uv".to_string()),
        "the grid's attributes too: {cols:?}"
    );
    assert_eq!(rows.len(), 16);
    assert!(e.time_of("grid").is_some());
    assert!(e.summary("grid", 0).unwrap().contains("16 points"));
    // The spreadsheet's tabs pick the domain.
    let [_, h] = e.viewport;
    e.pointer_down(SHEET_TAB[0] * 1.5, h - SHEET_HEIGHT + 5.0, 1, PLAIN);
    assert_eq!(e.sheet_domain, Domain::Face);
}

#[test]
fn a_failure_is_shown_on_its_node() {
    let mut e = editor(
        r#"{"nodes": [{"id": "o", "type": "ObjectInfo", "inputs": {"Object": "nope"}}], "output": {"node": "o", "socket": "Geometry"}}"#,
    );
    assert!(e.evaluate().is_err());
    assert_eq!(e.failed(), Some("o"));
}

/// A tree opened shows all its nodes, clear of the panel.
#[test]
fn opening_a_tree_fits_it_in_view() {
    let mut e = NodeEditor::new(NodeTree::from_json(super::DEMO).unwrap());
    e.resize(900.0, 700.0);
    for n in e.current().nodes.clone() {
        let a = e.to_screen(e.place(&n.id));
        let b = e.to_screen([
            e.place(&n.id)[0] + NODE_WIDTH,
            e.place(&n.id)[1] + e.height(&n),
        ]);
        assert!(
            a[0] >= 0.0 && a[1] >= 0.0 && b[0] <= 900.0 - PANEL_WIDTH && b[1] <= 700.0,
            "{} at {a:?}–{b:?}",
            n.id
        );
    }
    // And no two nodes overlap.
    let nodes = e.current().nodes.clone();
    for (i, a) in nodes.iter().enumerate() {
        for b in &nodes[i + 1..] {
            let (pa, pb) = (e.place(&a.id), e.place(&b.id));
            let apart = pa[0] + NODE_WIDTH <= pb[0]
                || pb[0] + NODE_WIDTH <= pa[0]
                || pa[1] + e.height(a) <= pb[1]
                || pb[1] + e.height(b) <= pa[1];
            assert!(apart, "{} and {} overlap", a.id, b.id);
        }
    }
}

#[test]
fn it_draws() {
    let mut e = editor(TWO);
    e.connect(("grid", 0), ("up", 1)).unwrap();
    e.evaluate().unwrap();
    e.set_viewer("up", 0);
    e.selection = ["up".to_string()].into();
    e.frame_selected("Lift");
    e.open_palette([100.0, 300.0]);
    let mut ui = Ui::new();
    let root = ui.root();
    e.build(&mut ui, root);
    ui.layout(1400.0, 900.0, &mut FixedWidthText(7.0));
    // Something under each node's title.
    for id in ["grid", "up"] {
        let p = e.to_screen(e.place(id));
        assert!(ui.hit_test(p[0] + 20.0, p[1] + 8.0).is_some(), "{id}");
    }
    // Zoomed out and panned, still drawn.
    e.pinch(0.5, 700.0, 450.0);
    let mut ui = Ui::new();
    let root = ui.root();
    e.build(&mut ui, root);
    ui.layout(1400.0, 900.0, &mut FixedWidthText(7.0));
}
