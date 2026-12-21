//! The editor drawn: threers-ui nodes for the canvas, its nodes and wires,
//! the palette, the parameter panel and the spreadsheet, all placed in the
//! editor's own pixels from its state. Built afresh whenever the editor
//! asks ([`NodeEditor::needs_redraw`]); a host lays the [`Ui`] out and
//! paints it as it paints any other.

use crate::ui::{Edges, FontWeight, Length, NodeId, Position, Rgba, Style, TextAlign, Ui};

use super::{
    Hit, NodeEditor, HEADER, NODE_WIDTH, PANEL_ROW, PANEL_TITLE, PANEL_WIDTH, ROW, SHEET_DOMAINS,
    SHEET_HEIGHT, SHEET_TAB,
};

const fn hex(c: u32) -> Rgba {
    [
        ((c >> 16) & 255) as f32 / 255.0,
        ((c >> 8) & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0,
        1.0,
    ]
}

const CANVAS: Rgba = hex(0x1c1c1f);
const NODE: Rgba = hex(0x2c2c31);
const TEXT: Rgba = hex(0xe4e4e8);
const DIM: Rgba = hex(0x8d8d96);
const ACCENT: Rgba = hex(0x4c9bff);
const FAILED: Rgba = hex(0xff5a4f);
const WIRE: Rgba = hex(0xa0a0aa);
const GEOMETRY: Rgba = hex(0x00d6a3);
const FIELD: Rgba = hex(0x9a9ff0);
const PANEL: Rgba = hex(0x232327);

/// A header colour per node group, the same each time.
fn group_colour(group: &str) -> Rgba {
    let h = group
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (h % 360) as f32 / 360.0;
    // A dark, quiet colour of that hue.
    let k = |n: f32| {
        let x = (n + hue * 6.0) % 6.0;
        0.32 - 0.14 * (x.min(4.0 - x).clamp(0.0, 1.0))
    };
    [k(5.0), k(3.0), k(1.0), 1.0]
}

fn boxed(x: f32, y: f32, w: f32, h: f32) -> Style {
    Style {
        position: Position::Absolute,
        left: Length::Px(x),
        top: Length::Px(y),
        width: Length::Px(w),
        height: Length::Px(h),
        ..Style::default()
    }
}

/// A line of text at `(x, y)`, `w` wide, aligned.
fn label(
    ui: &mut Ui,
    parent: NodeId,
    (x, y, w): (f32, f32, f32),
    size: f32,
    colour: Rgba,
    align: TextAlign,
    text: &str,
) -> NodeId {
    let mut s = boxed(x, y, w, size * 1.4);
    s.color = colour;
    s.color_set = true;
    s.font_size = size;
    s.font_size_set = true;
    s.text_align = align;
    s.text_align_set = true;
    s.ellipsis = true;
    s.clip = true;
    let b = ui.add_box(parent, s);
    ui.add_text(b, text);
    b
}

fn panel(
    ui: &mut Ui,
    parent: NodeId,
    (x, y, w, h): (f32, f32, f32, f32),
    colour: Rgba,
    radius: f32,
) -> NodeId {
    let mut s = boxed(x, y, w, h);
    s.background = Some(colour);
    s.border_radius = Length::Px(radius);
    ui.add_box(parent, s)
}

/// A wire's path, from an output to an input: leaving and arriving level.
fn wire_path(a: [f32; 2], b: [f32; 2]) -> String {
    let dx = ((b[0] - a[0]).abs() * 0.5).max(30.0);
    format!(
        "M{} {} C{} {} {} {} {} {}",
        a[0],
        a[1],
        a[0] + dx,
        a[1],
        b[0] - dx,
        b[1],
        b[0],
        b[1]
    )
}

impl NodeEditor {
    /// The editor as threers-ui nodes under `parent`, filling the viewport
    /// (see [`resize`](Self::resize)).
    pub fn build(&self, ui: &mut Ui, parent: NodeId) {
        let [w, h] = self.viewport;
        let z = self.zoom;
        let mut root = boxed(0.0, 0.0, w, h);
        root.background = Some(CANVAS);
        root.clip = true;
        let root = ui.add_box(parent, root);
        let tree = self.current();
        let screen = |p: [f32; 2]| self.to_screen(p);

        // Frames, behind everything.
        for f in self.frames() {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for id in &f.nodes {
                let Some(n) = tree.nodes.iter().find(|n| &n.id == id) else {
                    continue;
                };
                let p = self.place(id);
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [
                    hi[0].max(p[0] + NODE_WIDTH),
                    hi[1].max(p[1] + self.height(n)),
                ];
            }
            if lo[0] > hi[0] {
                continue;
            }
            let (a, b) = (
                screen([lo[0] - 16.0, lo[1] - 34.0]),
                screen([hi[0] + 16.0, hi[1] + 16.0]),
            );
            panel(
                ui,
                root,
                (a[0], a[1], b[0] - a[0], b[1] - a[1]),
                [0.55, 0.6, 0.75, 0.12],
                8.0,
            );
            label(
                ui,
                root,
                (a[0] + 8.0, a[1] + 6.0, b[0] - a[0] - 16.0),
                13.0 * z,
                DIM,
                TextAlign::Start,
                &f.label,
            );
        }

        // Wires: one path of them all, and the one being dragged.
        let paths: Vec<String> = self
            .wires()
            .iter()
            .map(|wr| {
                wire_path(
                    screen(self.output_at(&wr.from.0, wr.from.1)),
                    screen(self.input_at(&wr.to.0, wr.to.1)),
                )
            })
            .collect();
        let mut s = boxed(0.0, 0.0, w, h);
        s.color = WIRE;
        s.color_set = true;
        if !paths.is_empty() {
            ui.add_path(
                root,
                s.clone(),
                paths,
                [0.0, 0.0, w, h],
                Some(2.0 * z.max(0.5)),
                false,
            );
        }
        if let Some((a, b)) = self.loose_wire() {
            s.color = ACCENT;
            ui.add_path(
                root,
                s,
                vec![wire_path(screen(a), screen(b))],
                [0.0, 0.0, w, h],
                Some(2.0 * z.max(0.5)),
                false,
            );
        }

        // Nodes.
        let output = tree.output.as_ref().map(|(o, _)| o.as_str());
        for n in &tree.nodes {
            let t = self.node_type(n);
            let p = screen(self.place(&n.id));
            let (nw, nh) = (NODE_WIDTH * z, self.height(n) * z);
            let failed = self.failed() == Some(n.id.as_str());
            let selected = self.selection.contains(&n.id);
            let mut s = boxed(p[0], p[1], nw, nh);
            s.background = Some(NODE);
            s.border_radius = Length::Px(6.0 * z);
            if failed || selected || output == Some(n.id.as_str()) {
                s.border = Edges::all(if failed || selected { 2.0 } else { 1.0 });
                s.border_color = if failed {
                    FAILED
                } else if selected {
                    ACCENT
                } else {
                    DIM
                };
            }
            let body = ui.add_box(root, s);
            // The title bar: type, and the time it took.
            let mut hs = boxed(0.0, 0.0, nw, HEADER * z);
            hs.background = Some(group_colour(&t.group));
            hs.corner_radii = Some([
                Length::Px(6.0 * z),
                Length::Px(6.0 * z),
                Length::Px(0.0),
                Length::Px(0.0),
            ]);
            ui.add_box(body, hs);
            // The tree's output and the viewed node say so (in text: not
            // every font a host has draws symbols).
            let out = if output == Some(n.id.as_str()) {
                "out · "
            } else {
                ""
            };
            let viewed = self.viewer.as_ref().is_some_and(|(v, _)| v == &n.id);
            let viewer = if viewed { "view · " } else { "" };
            let colour = if out.is_empty() && viewer.is_empty() {
                TEXT
            } else {
                hex(0xffd479)
            };
            label(
                ui,
                body,
                (6.0 * z, 4.0 * z, nw * 0.68),
                11.0 * z,
                colour,
                TextAlign::Start,
                &format!("{out}{viewer}{}", n.kind),
            );
            if let Some((secs, reused)) = self.time_of(&n.id) {
                let t = if reused {
                    "—".to_string()
                } else if secs >= 0.001 {
                    format!("{:.1} ms", secs * 1e3)
                } else {
                    format!("{:.0} µs", secs * 1e6)
                };
                label(
                    ui,
                    body,
                    (nw * 0.62, 4.5 * z, nw * 0.35),
                    9.5 * z,
                    DIM,
                    TextAlign::End,
                    &t,
                );
            }
            // Outputs, right; inputs, left, with their values.
            for (k, name) in t.outputs.iter().enumerate() {
                let y = (HEADER + ROW * k as f32 + 2.0) * z;
                label(
                    ui,
                    body,
                    (8.0 * z, y, nw - 20.0 * z),
                    10.5 * z,
                    TEXT,
                    TextAlign::End,
                    name,
                );
                let at = screen(self.output_at(&n.id, k));
                let geo = t.kind.contains("Geometry")
                    || [
                        "Mesh",
                        "Curve",
                        "Points",
                        "Instances",
                        "Geometry",
                        "Volume",
                        "Grid",
                        "Image",
                    ]
                    .contains(&name.as_str());
                dot(ui, root, at, z, if geo { GEOMETRY } else { FIELD });
            }
            for (k, (name, geo)) in t.inputs.iter().enumerate() {
                let y = (HEADER + ROW * (t.outputs.len() + k) as f32 + 2.0) * z;
                label(
                    ui,
                    body,
                    (10.0 * z, y, nw * 0.45),
                    10.5 * z,
                    TEXT,
                    TextAlign::Start,
                    name,
                );
                let linked = matches!(
                    n.inputs.get(name),
                    Some(super::Input::Link { .. } | super::Input::Links(_))
                );
                let editing = self
                    .editing
                    .as_ref()
                    .filter(|e| e.node == n.id && &e.input == name);
                let value = match editing {
                    Some(e) => format!("{}▏", e.text),
                    None if linked => String::new(),
                    None => n
                        .inputs
                        .get(name)
                        .map(super::input_text)
                        .unwrap_or_else(|| "·".into()),
                };
                if !value.is_empty() {
                    let mut vs = boxed(nw * 0.47, y - 1.0 * z, nw * 0.5, ROW * z - 2.0 * z);
                    vs.background = Some(if editing.is_some() {
                        hex(0x3a3f4d)
                    } else {
                        hex(0x24242a)
                    });
                    vs.border_radius = Length::Px(3.0 * z);
                    ui.add_box(body, vs);
                    label(
                        ui,
                        body,
                        (nw * 0.49, y, nw * 0.46),
                        10.0 * z,
                        if editing.is_some() { TEXT } else { DIM },
                        TextAlign::End,
                        &value,
                    );
                }
                dot(
                    ui,
                    root,
                    screen(self.input_at(&n.id, k)),
                    z,
                    if *geo { GEOMETRY } else { FIELD },
                );
            }
        }

        // The selection box.
        if let Some((a, b)) = self.selecting() {
            let (a, b) = (screen(a), screen(b));
            let mut s = boxed(
                a[0].min(b[0]),
                a[1].min(b[1]),
                (a[0] - b[0]).abs(),
                (a[1] - b[1]).abs(),
            );
            s.background = Some([ACCENT[0], ACCENT[1], ACCENT[2], 0.15]);
            s.border = Edges::all(1.0);
            s.border_color = ACCENT;
            ui.add_box(root, s);
        }

        // What the socket under the pointer gives.
        if let Hit::Output(id, k) = self.hit(self.pointer)
            && let Some(text) = self.summary(&id, k)
        {
            let at = screen(self.pointer);
            let tip = panel(
                ui,
                root,
                (at[0] + 14.0, at[1] + 10.0, 260.0, 22.0),
                hex(0x0f0f12),
                4.0,
            );
            label(
                ui,
                tip,
                (6.0, 3.0, 248.0),
                11.0,
                TEXT,
                TextAlign::Start,
                &text,
            );
        }

        // Where we are: the tree, or a group in it.
        let mut crumbs = String::from("Tree");
        for g in &self.path {
            crumbs.push_str(" › ");
            crumbs.push_str(g);
        }
        label(
            ui,
            root,
            (12.0, 8.0, 400.0),
            12.0,
            DIM,
            TextAlign::Start,
            &crumbs,
        );

        self.build_panel(ui, root);
        self.build_sheet(ui, root);
        self.build_palette(ui, root);
    }

    /// The modifier's parameters, down the right.
    fn build_panel(&self, ui: &mut Ui, root: NodeId) {
        let [w, h] = self.viewport;
        let p = panel(ui, root, (w - PANEL_WIDTH, 0.0, PANEL_WIDTH, h), PANEL, 0.0);
        let mut title = label(
            ui,
            p,
            (12.0, 8.0, PANEL_WIDTH - 24.0),
            12.0,
            TEXT,
            TextAlign::Start,
            "Parameters",
        );
        ui.update_style(title, |s| {
            s.font_weight = FontWeight::Bold;
            s.font_weight_set = true;
        });
        let params = self.parameters();
        if params.is_empty() {
            title = label(
                ui,
                p,
                (12.0, PANEL_TITLE, PANEL_WIDTH - 24.0),
                11.0,
                DIM,
                TextAlign::Start,
                "none: an input as @name makes one",
            );
            let _ = title;
        }
        for (k, (name, value)) in params.iter().enumerate() {
            let y = PANEL_TITLE + PANEL_ROW * k as f32;
            let editing = self
                .editing
                .as_ref()
                .filter(|e| e.node == super::PARAMETER && &e.input == name);
            label(
                ui,
                p,
                (12.0, y + 3.0, 90.0),
                11.0,
                TEXT,
                TextAlign::Start,
                name,
            );
            let text = editing.map_or_else(|| value.clone(), |e| format!("{}▏", e.text));
            let b = panel(
                ui,
                p,
                (104.0, y + 1.0, PANEL_WIDTH - 116.0, PANEL_ROW - 3.0),
                if editing.is_some() {
                    hex(0x3a3f4d)
                } else {
                    hex(0x2c2c31)
                },
                3.0,
            );
            label(
                ui,
                b,
                (6.0, 2.0, PANEL_WIDTH - 128.0),
                11.0,
                TEXT,
                TextAlign::End,
                &text,
            );
        }
        // What the last evaluation cost, all told.
        let total: f64 = self.modifier.stats().iter().map(|s| s.seconds).sum();
        let ran = self.modifier.stats().iter().filter(|s| !s.reused).count();
        let foot = match self.failed() {
            Some(id) => format!("failed at {id}"),
            None => format!("{ran} nodes ran, {:.1} ms", total * 1e3),
        };
        label(
            ui,
            p,
            (12.0, h - 26.0, PANEL_WIDTH - 24.0),
            11.0,
            if self.failed().is_some() { FAILED } else { DIM },
            TextAlign::Start,
            &foot,
        );
    }

    /// The viewed geometry's elements, along the bottom.
    fn build_sheet(&self, ui: &mut Ui, root: NodeId) {
        if self.viewer.is_none() {
            return;
        }
        let [w, h] = self.viewport;
        let width = w - PANEL_WIDTH;
        let p = panel(
            ui,
            root,
            (0.0, h - SHEET_HEIGHT, width, SHEET_HEIGHT),
            PANEL,
            0.0,
        );
        for (k, d) in SHEET_DOMAINS.iter().enumerate() {
            let on = *d == self.sheet_domain;
            let tab = panel(
                ui,
                p,
                (
                    k as f32 * SHEET_TAB[0],
                    0.0,
                    SHEET_TAB[0] - 2.0,
                    SHEET_TAB[1],
                ),
                if on { hex(0x3a3f4d) } else { hex(0x2c2c31) },
                0.0,
            );
            label(
                ui,
                tab,
                (6.0, 3.0, SHEET_TAB[0] - 12.0),
                11.0,
                if on { TEXT } else { DIM },
                TextAlign::Center,
                &format!("{d:?}"),
            );
        }
        let Some((cols, rows)) = self.sheet() else {
            label(
                ui,
                p,
                (10.0, SHEET_TAB[1] + 8.0, width - 20.0),
                11.0,
                DIM,
                TextAlign::Start,
                "nothing on this domain",
            );
            return;
        };
        let cw = ((width - 16.0) / cols.len().max(1) as f32).clamp(60.0, 220.0);
        let line = 16.0;
        for (c, name) in cols.iter().enumerate() {
            label(
                ui,
                p,
                (8.0 + c as f32 * cw, SHEET_TAB[1] + 4.0, cw - 6.0),
                11.0,
                TEXT,
                TextAlign::Start,
                name,
            );
        }
        let fit = ((SHEET_HEIGHT - SHEET_TAB[1] - 26.0) / line) as usize;
        for (r, row) in rows.iter().take(fit).enumerate() {
            for (c, cell) in row.iter().enumerate() {
                label(
                    ui,
                    p,
                    (
                        8.0 + c as f32 * cw,
                        SHEET_TAB[1] + 22.0 + r as f32 * line,
                        cw - 6.0,
                    ),
                    10.5,
                    DIM,
                    TextAlign::Start,
                    cell,
                );
            }
        }
    }

    /// The palette, where it was opened.
    fn build_palette(&self, ui: &mut Ui, root: NodeId) {
        let Some(pal) = &self.palette else { return };
        let at = self.to_screen(pal.at);
        let matches = self.palette_matches();
        let shown = matches.len().min(14);
        let p = panel(
            ui,
            root,
            (at[0], at[1], 260.0, 30.0 + shown as f32 * 20.0),
            hex(0x141417),
            6.0,
        );
        label(
            ui,
            p,
            (10.0, 7.0, 240.0),
            12.0,
            TEXT,
            TextAlign::Start,
            &format!("⌕ {}▏", pal.query),
        );
        let chosen = pal.chosen.min(matches.len().saturating_sub(1));
        for (k, t) in matches.iter().take(shown).enumerate() {
            let y = 28.0 + k as f32 * 20.0;
            if k == chosen {
                panel(
                    ui,
                    p,
                    (4.0, y, 252.0, 19.0),
                    [ACCENT[0], ACCENT[1], ACCENT[2], 0.35],
                    3.0,
                );
            }
            label(
                ui,
                p,
                (10.0, y + 2.0, 150.0),
                11.5,
                TEXT,
                TextAlign::Start,
                &t.kind,
            );
            label(
                ui,
                p,
                (160.0, y + 3.0, 92.0),
                10.0,
                DIM,
                TextAlign::End,
                &t.group,
            );
        }
    }
}

/// A socket: a dot at screen point `at`.
fn dot(ui: &mut Ui, root: NodeId, at: [f32; 2], z: f32, colour: Rgba) {
    let r = 4.5 * z.max(0.6);
    let mut s = boxed(at[0] - r, at[1] - r, 2.0 * r, 2.0 * r);
    s.background = Some(colour);
    s.border_radius = Length::Px(r);
    s.border = Edges::all(1.0);
    s.border_color = hex(0x101012);
    ui.add_box(root, s);
}
