//! Drawing sheets: views of a part with its dimensions, on paper.

use super::build::Frame;
use super::dimension::{Dimension, DimensionStyle};
use super::history::{EdgeRef, FaceRef, Part};
use super::holes::HoleStep;
use super::marks::{letters, seen_holes, Finish, Weld};
use super::mates::{place, Place};
use super::project::{project, Axis, LineOf, ProjectOptions, ProjectedLine, Projection, Shown};
use super::slots::Slots;
use super::tolerance::Tolerance;
use crate::brep::Surface;
use crate::exporters::{
    write_pdf, DxfDocument, DxfEntity, DxfLayer, DxfLineType, DxfUnits, SvgDocument, SvgNode,
    SvgStyle, SvgTextAnchor, SvgUnit,
};
use crate::nurbs::{v3, V3};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

type V2 = [f64; 2];

/// A view of a [`Sheet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub(super) u64);
/// A dimension or a note of a [`Sheet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteId(pub(super) u64);

/// Where a part is seen from, z being up and the front looking along y.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    /// From the front, the right and above, all alike.
    Iso,
}

impl Look {
    /// x to the right, y up, and the normal towards the eye.
    pub fn frame(self) -> Frame {
        let (x, y): (V3, V3) = match self {
            Look::Front => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Look::Back => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Look::Left => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
            Look::Right => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            Look::Top => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Look::Bottom => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            Look::Iso => {
                let s = 6.0f64.sqrt().recip();
                ([FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0], [-s, s, 2.0 * s])
            }
        };
        Frame {
            origin: [0.0; 3],
            x,
            y,
        }
    }
}

/// Which side of the front view the others go: as seen from there (third,
/// America's) or as rolled over to there (first, Europe's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Angle {
    First,
    Third,
}

/// Where a cutting line is drawn, and what it is called.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub on: Option<ViewId>,
}

/// A small round piece of another view, drawn larger.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub name: String,
    /// The view it is of, and looks as.
    pub of: ViewId,
    /// What is in the middle, on which of the parts shown.
    pub part: usize,
    pub about: Spot,
    /// How much is seen around it, in the model's units.
    pub radius: f64,
}

/// One view on a sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetView {
    /// x to the right, y up and the normal towards the eye. For a section,
    /// its plane is the cut.
    pub look: Frame,
    /// Millimetres on paper for each unit of the model.
    pub scale: f64,
    /// The middle of the view, in millimetres from the sheet's lower left.
    pub at: V2,
    /// Draws what is behind something, dashed.
    pub hidden: bool,
    /// Draws where faces run smoothly into each other, thin.
    pub smooth: bool,
    pub section: Option<Section>,
    /// A piece of another view, whose `look` and cut it has whatever its own
    /// say.
    pub detail: Option<Detail>,
}

/// A point or a line to measure from.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// A straight edge, or a flat face seen edge on, wherever along it suits;
    /// the centre of a circle or of a round face; the origin of a frame.
    At(Place),
    /// Where two edges meet.
    Corner(EdgeRef, EdgeRef),
}

impl<T: Into<Place>> From<T> for Spot {
    fn from(p: T) -> Self {
        Spot::At(p.into())
    }
}

/// What a dimension measures, as the view shows it. `out` is how far away it
/// is drawn, in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub enum Measure {
    /// How far apart two things are from left to right, drawn above the view,
    /// or below it for an `out` less than 0.
    Across {
        from: Spot,
        to: Spot,
        out: f64,
    },
    /// From bottom to top, drawn to the right of the view, or to the left.
    Up {
        from: Spot,
        to: Spot,
        out: f64,
    },
    /// Straight from one to the other; square to an edge or a face, if one
    /// is.
    Apart {
        from: Spot,
        to: Spot,
        out: f64,
    },
    /// A straight edge's length.
    Length {
        of: EdgeRef,
        out: f64,
    },
    /// A round edge's size, written `towards` an angle in radians.
    Diameter {
        of: EdgeRef,
        towards: f64,
        out: f64,
    },
    Radius {
        of: EdgeRef,
        towards: f64,
        out: f64,
    },
    /// Between two straight edges.
    Angle {
        a: EdgeRef,
        b: EdgeRef,
        out: f64,
    },
}

/// Something written on a view.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Dimension {
        view: ViewId,
        /// Which of the parts shown each end is on.
        parts: [usize; 2],
        measure: Measure,
        /// What is written, `<>` being the figure: `4× <> H7`.
        text: String,
    },
    /// Words with a line to what they are about.
    Leader {
        view: ViewId,
        part: usize,
        to: Spot,
        /// Where the words are from there, in millimetres.
        by: V2,
        text: String,
        /// In a circle, as an item's number is.
        ringed: bool,
    },
    /// Boxes with how far a face or an edge may be from true, with a line to
    /// it; the boxes of each requirement under those of the last.
    Tolerance {
        view: ViewId,
        part: usize,
        to: Spot,
        by: V2,
        frames: Vec<Tolerance>,
    },
    /// A letter in a box on a filled triangle: what tolerances are measured
    /// from.
    Datum {
        view: ViewId,
        part: usize,
        on: Spot,
        by: V2,
        name: String,
    },
    /// How a joint is welded, with a line to it.
    Weld {
        view: ViewId,
        part: usize,
        to: Spot,
        by: V2,
        weld: Weld,
    },
    /// How smooth a surface is to be. It stands on the surface, or for a `by`
    /// that is not 0 on a shelf with a line to it.
    Finish {
        view: ViewId,
        part: usize,
        on: Spot,
        by: V2,
        finish: Finish,
    },
    /// Every round hole of a part that is seen end on, with a name beside it
    /// and a table of where each is, across and up from `from`, and what
    /// size. Like all notes it follows the part.
    Holes {
        view: ViewId,
        part: usize,
        from: Spot,
        /// The table's upper left, in millimetres on the sheet.
        at: V2,
    },
}

impl Note {
    /// The view it is on.
    pub fn view(&self) -> ViewId {
        match self {
            Note::Dimension { view, .. }
            | Note::Leader { view, .. }
            | Note::Tolerance { view, .. }
            | Note::Datum { view, .. }
            | Note::Weld { view, .. }
            | Note::Finish { view, .. }
            | Note::Holes { view, .. } => *view,
        }
    }
}

/// Rows of text in boxes, as a list of parts.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetTable {
    /// The upper left, in millimetres.
    pub at: V2,
    pub widths: Vec<f64>,
    pub rows: Vec<Vec<String>>,
}

/// A drawing of a part or an assembly.
///
/// It keeps what is measured by name, not the lines, so
/// [`draw`](Self::draw) with a rebuilt part gives its drawing with the new
/// figures.
///
/// ```
/// use threers::cad::{Angle, Feature, Frame, History, Measure, Note, Sheet, Sketch};
/// use threers::Params;
///
/// let mut sketch = Sketch::new();
/// sketch.polygon(&[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]]);
/// let mut part = History::new(1e-3);
/// let outline = part.add("outline", Feature::sketch(sketch, Frame::XY));
/// part.add("plate", Feature::extrude(outline, 12.0));
/// let part = part.rebuild(&Params::new())?;
///
/// let mut sheet = Sheet::new([297.0, 210.0]);
/// sheet.title = vec![("Title".into(), "Plate".into())];
/// let [front, ..] = sheet.standard_views(&[part.into()], Angle::First);
/// // The front's bottom edge.
/// let bottom = (0..part.body.edges().len())
///     .find(|&e| {
///         let ends = &part.body.edges()[e].vertices;
///         ends.iter().all(|&v| part.body.vertices()[v][1..] == [0.0, 0.0])
///     })
///     .and_then(|e| part.edge_ref(e))
///     .unwrap();
/// sheet.dimension(front, Measure::Length { of: bottom, out: -8.0 });
/// let drawing = sheet.draw(&[part.into()]);
/// assert!(drawing.texts.iter().any(|t| t.text == "60"));
/// assert!(drawing.to_pdf().starts_with(b"%PDF"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// Width and height in millimetres.
    pub size: V2,
    /// How figures are written. Its `size`, the arrows' length, is in
    /// millimetres.
    pub style: DimensionStyle,
    /// The height of the lettering in millimetres.
    pub lettering: f64,
    /// From the sheet's edge to the frame around it; none for 0.
    pub margin: f64,
    /// What each box of the title block is for and what it says, the first
    /// the largest; none for no title block.
    pub title: Vec<(String, String)>,
    /// How far a line may be from the true curve, in millimetres on paper.
    pub tolerance: f64,
    pub tables: Vec<SheetTable>,
    pub(super) views: Slots<SheetView>,
    pub(super) notes: Slots<Note>,
}

/// Kinds of line, and layers of a DXF file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    Visible,
    Hidden,
    /// Where faces run smoothly into each other.
    Smooth,
    /// The bottoms of threads.
    Thread,
    /// Middles of round things.
    Center,
    /// A section's cutting line.
    Cutting,
    Hatch,
    Dimension,
    /// The sheet's own frame, title block and tables.
    Border,
}

impl LineKind {
    const ALL: [LineKind; 9] = [
        LineKind::Visible,
        LineKind::Hidden,
        LineKind::Smooth,
        LineKind::Thread,
        LineKind::Center,
        LineKind::Cutting,
        LineKind::Hatch,
        LineKind::Dimension,
        LineKind::Border,
    ];

    /// Its layer, how wide it is in millimetres, its dashes, and its colour
    /// in a DXF file.
    fn look(self) -> (&'static str, f64, DxfLineType, u8) {
        use DxfLineType::*;
        match self {
            LineKind::Visible => ("VISIBLE", 0.5, Continuous, 7),
            LineKind::Hidden => ("HIDDEN", 0.25, Dashed, 8),
            LineKind::Smooth => ("SMOOTH", 0.18, Continuous, 8),
            LineKind::Thread => ("THREAD", 0.25, Continuous, 8),
            LineKind::Center => ("CENTER", 0.18, Center, 4),
            LineKind::Cutting => ("CUTTING", 0.35, Center, 1),
            LineKind::Hatch => ("HATCH", 0.18, Continuous, 8),
            LineKind::Dimension => ("DIMENSION", 0.18, Continuous, 3),
            LineKind::Border => ("BORDER", 0.35, Continuous, 7),
        }
    }
}

/// A line on paper.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnLine {
    pub kind: LineKind,
    pub points: Vec<V2>,
    /// The centre and radius, if it is on a circle.
    pub round: Option<(V2, f64)>,
}

/// Lettering on paper.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnText {
    /// The middle of its baseline.
    pub at: V2,
    pub height: f64,
    /// Radians.
    pub angle: f64,
    pub text: String,
    pub kind: LineKind,
}

/// A sheet drawn, in millimetres from its lower left.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub size: V2,
    pub lines: Vec<DrawnLine>,
    /// Filled arrowheads.
    pub arrows: Vec<[V2; 3]>,
    pub texts: Vec<DrawnText>,
    /// Notes that are not drawn, and why: what they were about is gone, say.
    pub missing: Vec<(NoteId, String)>,
    /// Details that are not drawn, and why.
    pub unseen: Vec<(ViewId, String)>,
}

/// A view as drawn: what is seen, and where on paper it goes.
pub(super) struct Laid {
    view: SheetView,
    pub seen: Projection,
    /// The middle of what is seen, in the view.
    middle: V2,
    /// Its box on paper.
    pub lo: V2,
    pub hi: V2,
    /// How much of it is seen, for a detail.
    round: Option<f64>,
}

impl Laid {
    fn paper(&self, p: V2) -> V2 {
        [0, 1].map(|k| self.view.at[k] + (p[k] - self.middle[k]) * self.view.scale)
    }

    /// A point of a part, and how far towards the eye it is.
    fn point(&self, p: V3) -> (V2, f64) {
        let l = &self.view.look;
        let d = v3::sub(p, l.origin);
        let on = [v3::dot(d, l.x), v3::dot(d, l.y)];
        (self.paper(on), v3::dot(d, l.normal()) * self.view.scale)
    }

    /// What of a point, or of a line's points, is in a detail's circle.
    fn within(&self, p: Vec<V2>) -> Result<Vec<V2>, String> {
        let Some(r) = self.round else { return Ok(p) };
        let r = r * self.view.scale;
        let far = |a: V2| {
            let all = p.iter().copied();
            all.max_by(|p, q| apart(*p, a).total_cmp(&apart(*q, a)))
        };
        let outside = || "it is outside of the detail".to_string();
        let a = p.first().and_then(|p| far(*p)).ok_or_else(outside)?;
        let b = far(a).ok_or_else(outside)?;
        if apart(a, b) < 1e-9 {
            let inside = apart(a, self.view.at) <= r;
            return inside.then_some(p).ok_or_else(outside);
        }
        let (s, t) = chord(a, b, self.view.at, r).ok_or_else(outside)?;
        Ok([s, t].map(|t| mix(a, b, t)).to_vec())
    }
}

impl Sheet {
    /// An empty sheet, `[297.0, 210.0]` being A4 and `[420.0, 297.0]` A3.
    pub fn new(size: V2) -> Sheet {
        Sheet {
            size,
            style: DimensionStyle {
                size: 3.0,
                ..DimensionStyle::default()
            },
            lettering: 3.5,
            margin: 10.0,
            title: Vec::new(),
            tolerance: 0.02,
            tables: Vec::new(),
            views: Slots::default(),
            notes: Slots::default(),
        }
    }

    pub fn view(&mut self, look: impl Into<Frame>, scale: f64, at: V2) -> ViewId {
        ViewId(self.views.push(SheetView {
            look: look.into(),
            scale,
            at,
            hidden: true,
            smooth: false,
            section: None,
            detail: None,
        }))
    }

    /// What is within `radius` of something in another view, drawn larger,
    /// with a circle around it there. It is of the first part shown until
    /// [`SheetView::detail`] says another.
    pub fn detail(
        &mut self,
        name: &str,
        of: ViewId,
        about: impl Into<Spot>,
        radius: f64,
        scale: f64,
        at: V2,
    ) -> ViewId {
        let id = self.view(Look::Front, scale, at);
        if let Some(v) = self.edit_view(id) {
            v.hidden = false;
            v.detail = Some(Detail {
                name: name.into(),
                of,
                part: 0,
                about: about.into(),
                radius,
            });
        }
        id
    }

    /// A view of what is behind `plane`, seen against its normal, with the
    /// cutting line drawn `on` another view.
    pub fn section(
        &mut self,
        name: &str,
        plane: Frame,
        scale: f64,
        at: V2,
        on: Option<ViewId>,
    ) -> ViewId {
        let id = self.view(plane, scale, at);
        if let Some(v) = self.edit_view(id) {
            v.hidden = false;
            v.section = Some(Section {
                name: name.into(),
                on,
            });
        }
        id
    }

    pub fn views(&self) -> impl Iterator<Item = (ViewId, &SheetView)> {
        self.views.iter().map(|(i, v)| (ViewId(i), v))
    }

    pub fn edit_view(&mut self, id: ViewId) -> Option<&mut SheetView> {
        self.views.get_mut(id.0)
    }

    /// Who makes what is new on it from now on.
    pub(super) fn set_site(&mut self, site: u32) {
        self.views.site = site;
        self.notes.site = site;
    }

    /// Takes a view away, and what is written on it.
    pub fn remove_view(&mut self, id: ViewId) -> Option<SheetView> {
        let view = self.views.take(id.0)?;
        let on = self.notes().filter(|n| n.1.view() == id);
        let on: Vec<NoteId> = on.map(|n| n.0).collect();
        on.into_iter().for_each(|n| {
            self.remove_note(n);
        });
        Some(view)
    }

    /// A front, a side and a top view that line up, and one from a corner, in
    /// the largest usual scale that fits, 1:2 or 5:1 say, clear of the title
    /// block.
    pub fn standard_views(&mut self, shown: &[Shown], angle: Angle) -> [ViewId; 4] {
        let side = match angle {
            Angle::First => Look::Left,
            Angle::Third => Look::Right,
        };
        let looks = [Look::Front, side, Look::Top, Look::Iso];
        let [front, _, top, iso] = looks.map(|l| extent(shown, &l.frame()));
        let ([w, h], d) = (front, top[1]);
        // Between views, and around them, there is to be room for dimensions.
        let gap = (0.09 * self.size[0].min(self.size[1])).max(4.0 * self.lettering);
        let floor = self.margin + self.title_height();
        let room = [
            self.size[0] - 2.0 * self.margin - 3.0 * gap,
            self.size[1] - self.margin - floor - 3.0 * gap,
        ];
        let fit = |w: f64, h: f64, room: V2| usual_scale((room[0] / w).min(room[1] / h));
        let scale = fit(w + d, h + d, room);
        let [w, h, d] = [w, h, d].map(|v| v * scale);
        // What is over goes between and around.
        let gap = [
            gap + (room[0] - w - d).max(0.0) / 3.0,
            gap + (room[1] - h - d).max(0.0) / 3.0,
        ];
        let x = [
            self.margin + gap[0] + w / 2.0,
            self.margin + 2.0 * gap[0] + w + d / 2.0,
        ];
        let y = match angle {
            Angle::Third => [floor + gap[1] + h / 2.0, floor + 2.0 * gap[1] + h + d / 2.0],
            Angle::First => [floor + 2.0 * gap[1] + d + h / 2.0, floor + gap[1] + d / 2.0],
        };
        let corner = [d + 0.8 * gap[0], d + 0.8 * gap[1]];
        let small = fit(iso[0], iso[1], corner).min(scale);
        let at = [[x[0], y[0]], [x[1], y[0]], [x[0], y[1]], [x[1], y[1]]];
        let ids = [0, 1, 2, 3].map(|i| {
            let scale = if i == 3 { small } else { scale };
            self.view(looks[i], scale, at[i])
        });
        if let Some(v) = self.edit_view(ids[3]) {
            v.hidden = false;
        }
        ids
    }

    pub fn note(&mut self, note: Note) -> NoteId {
        NoteId(self.notes.push(note))
    }

    /// Measures something of the first part shown.
    pub fn dimension(&mut self, view: ViewId, measure: Measure) -> NoteId {
        self.note(Note::Dimension {
            view,
            parts: [0, 0],
            measure,
            text: "<>".into(),
        })
    }

    pub fn notes(&self) -> impl Iterator<Item = (NoteId, &Note)> {
        self.notes.iter().map(|(i, n)| (NoteId(i), n))
    }

    pub fn edit_note(&mut self, id: NoteId) -> Option<&mut Note> {
        self.notes.get_mut(id.0)
    }

    pub fn remove_note(&mut self, id: NoteId) -> Option<Note> {
        self.notes.take(id.0)
    }

    /// Draws everything. A note whose edge or face is gone, or cannot be
    /// measured from where the view is, is in [`Drawing::missing`] instead.
    pub fn draw(&self, shown: &[Shown]) -> Drawing {
        let mut out = Drawing {
            size: self.size,
            ..Drawing::default()
        };
        let lay = |(id, v)| Some((id, self.lay(v, shown)?));
        let mut laid: BTreeMap<ViewId, Laid> = self.views().filter_map(lay).collect();
        for (id, v) in self.views() {
            let Some(d) = &v.detail else { continue };
            match self.lay_detail(v, d, &laid, shown) {
                Ok(l) => {
                    laid.insert(id, l);
                }
                Err(why) => out.unseen.push((id, why)),
            }
        }
        for l in laid.values() {
            self.draw_view(l, &mut out);
        }
        for l in laid.values() {
            match &l.view.detail {
                Some(d) => self.draw_detail_marks(l, d, &laid, &mut out),
                None => self.draw_section_marks(l, &laid, &mut out),
            }
        }
        for (id, note) in self.notes() {
            let mut own = Drawing::default();
            match self.draw_note(note, &laid, shown, &mut own) {
                Ok(()) => {
                    out.lines.append(&mut own.lines);
                    out.arrows.append(&mut own.arrows);
                    out.texts.append(&mut own.texts);
                }
                Err(why) => out.missing.push((id, why)),
            }
        }
        self.draw_border(&mut out);
        out
    }

    /// Lays out any view but a detail.
    pub(super) fn lay(&self, view: &SheetView, shown: &[Shown]) -> Option<Laid> {
        if !(view.scale > 0.0 && view.scale.is_finite()) || view.detail.is_some() {
            return None;
        }
        let seen = project(shown, &view.look, &self.seen_as(view, view.scale));
        let (lo, hi) = seen.bounds?;
        let half = [0, 1].map(|k| 0.5 * (hi[k] - lo[k]) * view.scale);
        Some(Laid {
            view: view.clone(),
            middle: [0, 1].map(|k| 0.5 * (lo[k] + hi[k])),
            seen,
            lo: [0, 1].map(|k| view.at[k] - half[k]),
            hi: [0, 1].map(|k| view.at[k] + half[k]),
            round: None,
        })
    }

    fn seen_as(&self, view: &SheetView, scale: f64) -> ProjectOptions {
        ProjectOptions {
            tolerance: self.tolerance / scale,
            cut: view.section.is_some().then_some(2.5 / scale),
        }
    }

    fn lay_detail(
        &self,
        view: &SheetView,
        d: &Detail,
        laid: &BTreeMap<ViewId, Laid>,
        shown: &[Shown],
    ) -> Result<Laid, String> {
        let sound = |v: f64| v > 0.0 && v.is_finite();
        if !sound(view.scale) || !sound(d.radius) {
            return Err("its scale or its radius is not a size".into());
        }
        let of = laid.get(&d.of);
        let of = of.ok_or("the view it is of shows nothing")?;
        if of.view.detail.is_some() {
            return Err("it is of a detail itself".into());
        }
        let part = shown.get(d.part).ok_or("its part is not shown")?;
        let c = mean(&spots(of, part, &d.about)?);
        let middle = [0, 1].map(|k| of.middle[k] + (c[k] - of.view.at[k]) / of.view.scale);
        let seen = project(shown, &of.view.look, &self.seen_as(&of.view, view.scale));
        let half = d.radius * view.scale;
        Ok(Laid {
            view: SheetView {
                look: of.view.look,
                section: of.view.section.clone(),
                ..view.clone()
            },
            seen: clipped(seen, middle, d.radius),
            middle,
            lo: view.at.map(|c| c - half),
            hi: view.at.map(|c| c + half),
            round: Some(d.radius),
        })
    }

    /// The circle around a detail and its name, and the circle it is from.
    fn draw_detail_marks(
        &self,
        l: &Laid,
        d: &Detail,
        all: &BTreeMap<ViewId, Laid>,
        out: &mut Drawing,
    ) {
        let h = 1.4 * self.lettering;
        out.circle(l.view.at, d.radius * l.view.scale);
        out.text(
            [l.view.at[0], l.lo[1] - 2.0 * h],
            h,
            0.0,
            format!("{} ({})", d.name, ratio(l.view.scale)),
            LineKind::Border,
        );
        let Some(of) = all.get(&d.of) else {
            return;
        };
        let (c, r) = (of.paper(l.middle), d.radius * of.view.scale);
        out.circle(c, r);
        // Beside it, away from the middle of the view.
        let side = |k: usize| if c[k] < of.view.at[k] { -1.0 } else { 1.0 };
        let u = [side(0) * FRAC_1_SQRT_2, side(1) * FRAC_1_SQRT_2];
        let at = along(c, u, r + 0.3 * h + 0.5 * h.max(width(&d.name, h)));
        let at = [at[0], at[1] - 0.36 * h];
        out.text(at, h, 0.0, d.name.clone(), LineKind::Border);
    }

    fn draw_view(&self, l: &Laid, out: &mut Drawing) {
        for s in &l.seen.lines {
            let kind = match s.of {
                LineOf::Visible => LineKind::Visible,
                LineOf::Hidden if l.view.hidden => LineKind::Hidden,
                LineOf::Smooth if l.view.smooth => LineKind::Smooth,
                LineOf::Thread => LineKind::Thread,
                _ => continue,
            };
            out.lines.push(DrawnLine {
                kind,
                points: s.points.iter().map(|&p| l.paper(p)).collect(),
                round: s.round.map(|(c, r)| (l.paper(c), r * l.view.scale)),
            });
        }
        for h in &l.seen.hatch {
            out.line(LineKind::Hatch, h.map(|p| l.paper(p)));
        }
        for a in &l.seen.axes {
            if a.is_hidden() && !l.view.hidden {
                continue;
            }
            match *a {
                Axis::End { at, radius, .. } => {
                    let c = l.paper(at);
                    let r = radius * l.view.scale + 2.5;
                    out.line(LineKind::Center, [[c[0] - r, c[1]], [c[0] + r, c[1]]]);
                    out.line(LineKind::Center, [[c[0], c[1] - r], [c[0], c[1] + r]]);
                }
                Axis::Side { from, to, .. } => {
                    let (a, b) = (l.paper(from), l.paper(to));
                    let u = toward(a, b).unwrap_or([0.0; 2]);
                    out.line(LineKind::Center, [along(a, u, -3.0), along(b, u, 3.0)]);
                }
            }
        }
    }

    fn draw_section_marks(&self, l: &Laid, all: &BTreeMap<ViewId, Laid>, out: &mut Drawing) {
        let Some(s) = &l.view.section else { return };
        let h = 1.4 * self.lettering;
        let under = [l.view.at[0], l.lo[1] - 2.0 * h];
        out.text(
            under,
            h,
            0.0,
            format!("{0}–{0} ({1})", s.name, ratio(l.view.scale)),
            LineKind::Border,
        );
        let Some(on) = s.on.and_then(|v| all.get(&v)) else {
            return;
        };
        // The plane as a line there, if that view sees it edge on.
        let n = l.view.look.normal();
        let look = &on.view.look;
        let Some(way) = v3::normalize(v3::cross(look.normal(), n)) else {
            return;
        };
        if v3::dot(look.normal(), n).abs() > 1e-9 {
            return;
        }
        let u = [v3::dot(way, look.x), v3::dot(way, look.y)];
        let sight = [-v3::dot(n, look.x), -v3::dot(n, look.y)];
        let p = on.point(l.view.look.origin).0;
        // As far as the view goes along it, and a little more.
        let corners = [on.lo, [on.hi[0], on.lo[1]], on.hi, [on.lo[0], on.hi[1]]];
        let t = corners.map(|c| (c[0] - p[0]) * u[0] + (c[1] - p[1]) * u[1]);
        let lo = t.into_iter().fold(f64::MAX, f64::min) - 6.0;
        let hi = t.into_iter().fold(f64::MIN, f64::max) + 6.0;
        let ends = [along(p, u, lo), along(p, u, hi)];
        out.line(LineKind::Cutting, ends);
        for (e, away) in [(ends[0], -1.0), (ends[1], 1.0)] {
            let tip = along(e, sight, 8.0);
            out.line(LineKind::Visible, [e, along(e, sight, 5.0)]);
            out.arrow(tip, sight, 1.2 * self.style.size);
            let c = along(along(e, sight, 4.0), u, away * h);
            out.text(
                [c[0], c[1] - 0.36 * h],
                h,
                0.0,
                s.name.clone(),
                LineKind::Border,
            );
        }
    }

    fn draw_note(
        &self,
        note: &Note,
        laid: &BTreeMap<ViewId, Laid>,
        shown: &[Shown],
        out: &mut Drawing,
    ) -> Result<(), String> {
        let view = |v: &ViewId| {
            let l = laid.get(v);
            l.ok_or_else(|| "its view shows nothing".to_string())
        };
        let part = |i: usize| {
            let p = shown.get(i);
            p.ok_or_else(|| format!("there is no part {i} shown"))
        };
        match note {
            Note::Dimension {
                view: v,
                parts,
                measure,
                text,
            } => {
                let parts = [part(parts[0])?, part(parts[1])?];
                self.draw_dimension(view(v)?, parts, measure, text, out)
            }
            Note::Tolerance {
                view: v,
                part: p,
                to,
                by,
                frames,
            } => {
                if frames.is_empty() {
                    return Err("it asks for nothing".into());
                }
                let (end, left) = self.lead(view(v)?, part(*p)?, to, *by, out)?;
                for (i, f) in frames.iter().enumerate() {
                    let y = end[1] - i as f64 * 2.0 * self.lettering;
                    f.draw([end[0], y], left, self, out)?;
                }
                Ok(())
            }
            Note::Weld {
                view: v,
                part: p,
                to,
                by,
                weld,
            } => {
                let (end, left) = self.lead(view(v)?, part(*p)?, to, *by, out)?;
                weld.draw(end, left, self, out)
            }
            Note::Finish {
                view: v,
                part: p,
                on,
                by,
                finish,
            } => {
                let (l, p) = (view(v)?, part(*p)?);
                if *by == [0.0, 0.0] {
                    finish.draw(mean(&spots(l, p, on)?), self, out);
                    return Ok(());
                }
                let (end, left) = self.lead(l, p, on, *by, out)?;
                let h = self.lettering;
                let way = if left { -1.0 } else { 1.0 };
                out.line(LineKind::Dimension, [end, [end[0] + way * 2.4 * h, end[1]]]);
                finish.draw([end[0] + way * 1.2 * h, end[1]], self, out);
                Ok(())
            }
            Note::Holes {
                view: v,
                part: p,
                from,
                at,
            } => {
                let (l, p) = (view(v)?, part(*p)?);
                let zero = mean(&spots(l, p, from)?);
                let found = seen_holes(p, &l.view.look, self);
                let h = self.lettering;
                let mut rows = vec![["Hole", "X", "Y", "Size"].map(String::from).to_vec()];
                let (mut kind, mut count, mut last) = (0, 0, None);
                for (says, hole) in found {
                    let on = l.point(p.pose.point(hole.at)).0;
                    let Ok(on) = l.within(vec![on]) else { continue };
                    let on = on[0];
                    if last.as_ref() != Some(&says) {
                        kind += usize::from(last.is_some());
                        count = 0;
                        last = Some(says.clone());
                    }
                    count += 1;
                    let name = format!("{}{count}", letters(kind));
                    // Up and to the right of its rim.
                    let widest = hole.steps.iter().map(|s| match *s {
                        HoleStep::Bore { diameter, .. } => diameter,
                        HoleStep::Cone { from, to, .. } => f64::max(from, to),
                    });
                    let r = 0.5 * widest.fold(hole.diameter, f64::max) * l.view.scale;
                    let to = along(on, [FRAC_1_SQRT_2, FRAC_1_SQRT_2], r + 0.3 * h);
                    let to = [to[0] + 0.5 * width(&name, h), to[1]];
                    out.text(to, h, 0.0, name.clone(), LineKind::Dimension);
                    let [x, y] = [0, 1].map(|k| (on[k] - zero[k]) / l.view.scale);
                    // No minus before a 0.
                    let figure = |v: f64| self.style.length(if v.abs() < 1e-9 { 0.0 } else { v });
                    rows.push(vec![name, figure(x), figure(y), says]);
                }
                if rows.len() == 1 {
                    return Err("no hole is seen end on there".into());
                }
                let wide = |k: usize| {
                    let w = rows.iter().map(|r| width(&r[k], h));
                    1.1 * w.fold(0.0, f64::max) + 1.5 * h
                };
                let widths = [0, 1, 2, 3].map(wide).to_vec();
                self.draw_table(
                    &SheetTable {
                        at: *at,
                        widths,
                        rows,
                    },
                    out,
                );
                Ok(())
            }
            Note::Datum {
                view: v,
                part: p,
                on,
                by,
                name,
            } => {
                let l = view(v)?;
                let on = spots(l, part(*p)?, on)?;
                let to = mean(&on);
                let end = [to[0] + by[0], to[1] + by[1]];
                let u = toward(to, end).ok_or("there is no line to draw")?;
                if name.is_empty() {
                    return Err("it has no name".into());
                }
                let h = self.lettering;
                // Flat on its edge, whichever way the box is from there.
                let edge = on.iter().find_map(|q| toward(on[0], *q));
                let mut n = edge.map_or(u, |e| [-e[1], e[0]]);
                if n[0] * u[0] + n[1] * u[1] < 0.0 {
                    n = [-n[0], -n[1]];
                }
                let tip = along(to, n, 0.9 * h);
                let e = [-n[1], n[0]];
                out.arrows
                    .push([tip, along(to, e, 0.55 * h), along(to, e, -0.55 * h)]);
                let half = [h.max(0.5 * width(name, h) + 0.4 * h), h];
                let u = toward(tip, end).unwrap_or(u);
                // Its line stops at the box around `end`.
                let reach = [0, 1].map(|k| half[k] / u[k].abs().max(1e-12));
                let stop = along(end, u, -reach[0].min(reach[1]));
                if (stop[0] - tip[0]) * u[0] + (stop[1] - tip[1]) * u[1] > 0.0 {
                    out.line(LineKind::Dimension, [tip, stop]);
                }
                out.boxed([end[0] - half[0], end[1] - h], [2.0 * half[0], 2.0 * h]);
                out.text(
                    [end[0], end[1] - 0.36 * h],
                    h,
                    0.0,
                    name.clone(),
                    LineKind::Dimension,
                );
                Ok(())
            }
            Note::Leader {
                view: v,
                part: p,
                to,
                by,
                text,
                ringed,
            } => {
                let l = view(v)?;
                let to = spots(l, part(*p)?, to)?;
                let to = mean(&to);
                let end = [to[0] + by[0], to[1] + by[1]];
                let u = toward(to, end).ok_or("there is no line to draw")?;
                out.arrow(to, [-u[0], -u[1]], self.style.size);
                out.line(LineKind::Dimension, [along(to, u, self.style.size), end]);
                let h = self.lettering;
                if *ringed {
                    let r = h.max(0.5 * width(text, h) + 0.3 * h);
                    let c = along(end, u, r);
                    out.circle(c, r);
                    out.text(
                        [c[0], c[1] - 0.36 * h],
                        h,
                        0.0,
                        text.clone(),
                        LineKind::Dimension,
                    );
                } else {
                    self.shelf(end, u, text, out);
                }
                Ok(())
            }
        }
    }

    /// An arrow to something from `by` away, and where it ends: to the left of
    /// it or not.
    fn lead(
        &self,
        l: &Laid,
        p: &Shown,
        to: &Spot,
        by: V2,
        out: &mut Drawing,
    ) -> Result<(V2, bool), String> {
        let middle = mean(&spots(l, p, to)?);
        let end = [middle[0] + by[0], middle[1] + by[1]];
        let u = toward(middle, end).ok_or("there is no line to draw")?;
        // To a circle's rim rather than its middle.
        let rim = match to {
            Spot::At(Place::Edge(e)) => round(l, p, e).ok(),
            _ => None,
        };
        let rim = rim.filter(|r| r.1 < apart(middle, end));
        let to = rim.map_or(middle, |(c, r)| along(c, u, r));
        out.arrow(to, [-u[0], -u[1]], self.style.size);
        out.line(LineKind::Dimension, [along(to, u, self.style.size), end]);
        Ok((end, u[0] < -1e-9))
    }

    /// Text on a level line that goes on from a leader's end.
    fn shelf(&self, end: V2, u: V2, text: &str, out: &mut Drawing) {
        let h = self.lettering;
        let w = width(text, h);
        let way = if u[0] < -1e-9 { -1.0 } else { 1.0 };
        out.line(LineKind::Dimension, [end, [end[0] + way * w, end[1]]]);
        let at = [end[0] + way * w / 2.0, end[1] + 0.3 * h];
        out.text(at, h, 0.0, text.into(), LineKind::Dimension);
    }

    fn draw_dimension(
        &self,
        l: &Laid,
        parts: [&Shown; 2],
        measure: &Measure,
        text: &str,
        out: &mut Drawing,
    ) -> Result<(), String> {
        let written = |figure: String| text.replace("<>", &figure);
        let real = |v: f64| self.style.length(v / l.view.scale);
        match measure {
            Measure::Across { from, to, out: by }
            | Measure::Up { from, to, out: by }
            | Measure::Apart { from, to, out: by } => {
                let a = spots(l, parts[0], from)?;
                let b = spots(l, parts[1], to)?;
                let u = match measure {
                    Measure::Across { .. } => [1.0, 0.0],
                    Measure::Up { .. } => [0.0, 1.0],
                    _ => across(&a, &b)?,
                };
                // Which side it goes on, and how far out.
                let (v, line) = match measure {
                    Measure::Across { .. } if *by < 0.0 => ([0.0, 1.0], Some(l.lo[1] + by)),
                    Measure::Across { .. } => ([0.0, 1.0], Some(l.hi[1] + by)),
                    Measure::Up { .. } if *by < 0.0 => ([1.0, 0.0], Some(l.lo[0] + by)),
                    Measure::Up { .. } => ([1.0, 0.0], Some(l.hi[0] + by)),
                    _ => ([-u[1], u[0]], None),
                };
                self.span(&a, &b, u, v, line, *by, &|v| written(real(v)), out)
            }
            Measure::Length { of, out: by } => {
                let (a, b) = straight(l, parts[0], of)?;
                let u = toward(a, b).ok_or("the edge is seen end on")?;
                // All of it, not what is left of it.
                [a, b]
                    .into_iter()
                    .try_for_each(|p| l.within(vec![p]).map(|_| ()))?;
                let v = [-u[1], u[0]];
                self.span(&[a], &[b], u, v, None, *by, &|v| written(real(v)), out)
            }
            Measure::Diameter {
                of,
                towards,
                out: by,
            }
            | Measure::Radius {
                of,
                towards,
                out: by,
            } => {
                let (c, r) = round(l, parts[0], of)?;
                let u = [towards.cos(), towards.sin()];
                let rim = along(c, u, r);
                let whole = matches!(measure, Measure::Diameter { .. });
                let figure = if whole {
                    format!("⌀{}", real(2.0 * r))
                } else {
                    format!("R{}", real(r))
                };
                // In from outside, or out from inside.
                let s = if *by < 0.0 { 1.0 } else { -1.0 };
                out.arrow(rim, [s * u[0], s * u[1]], self.style.size);
                let end = along(rim, u, *by);
                out.line(
                    LineKind::Dimension,
                    [along(rim, u, -s * self.style.size), end],
                );
                self.shelf(end, [-s * u[0], -s * u[1]], &written(figure), out);
                Ok(())
            }
            Measure::Angle { a, b, out: by } => {
                let (p, q) = (straight(l, parts[0], a)?, straight(l, parts[1], b)?);
                let (Some(u), Some(v)) = (toward(p.0, p.1), toward(q.0, q.1)) else {
                    return Err("an edge is seen end on".into());
                };
                let turn = u[0] * v[1] - u[1] * v[0];
                if turn.abs() < 1e-9 {
                    return Err("the edges are parallel".into());
                }
                let d = [q.0[0] - p.0[0], q.0[1] - p.0[1]];
                let corner = along(p.0, u, (d[0] * v[1] - d[1] * v[0]) / turn);
                // Each side towards its edge.
                let far = |(a, b): (V2, V2)| {
                    if apart(corner, a) > apart(corner, b) {
                        a
                    } else {
                        b
                    }
                };
                let (from, to) = (far(p), far(q));
                let d = Dimension::Angle {
                    corner: up(corner),
                    from: up(from),
                    to: up(to),
                    radius: by.abs().max(self.style.size),
                };
                let figure = self.style.angle(d.value());
                self.take(&d, out);
                let h = self.lettering;
                let mid = down(d.draw(&self.sized()).at);
                let u = toward(corner, mid).unwrap_or([0.0, 1.0]);
                // Clear of the arc whichever way it is from there.
                let text = written(figure);
                let clear = u[0].abs() * width(&text, h) / 2.0 + u[1].abs() * h / 2.0;
                let c = along(corner, u, by.abs().max(self.style.size) + clear + 1.0);
                out.text([c[0], c[1] - 0.36 * h], h, 0.0, text, LineKind::Dimension);
                Ok(())
            }
        }
    }

    fn sized(&self) -> DimensionStyle {
        self.style.clone()
    }

    /// A dimension's lines and arrows, laid flat.
    fn take(&self, d: &Dimension, out: &mut Drawing) {
        let d = d.draw(&self.sized());
        for l in &d.lines {
            out.line(LineKind::Dimension, l.map(down));
        }
        for a in &d.arrows {
            let [p, q, r] = a.map(down);
            // One of each two is seen edge on.
            let area = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
            if area.abs() > 1e-9 {
                out.arrows.push([p, q, r]);
            }
        }
    }

    /// A distance along `u` between the nearest of each side's points, its
    /// line `by` along `v` from them, or at `line`.
    #[allow(clippy::too_many_arguments)]
    fn span(
        &self,
        a: &[V2],
        b: &[V2],
        u: V2,
        v: V2,
        line: Option<f64>,
        by: f64,
        figure: &dyn Fn(f64) -> String,
        out: &mut Drawing,
    ) -> Result<(), String> {
        let on = |p: V2, w: V2| p[0] * w[0] + p[1] * w[1];
        for s in [a, b] {
            if s.iter().any(|p| (on(*p, u) - on(s[0], u)).abs() > 1e-6) {
                return Err("an edge or a face is not square to what is measured".into());
            }
        }
        let side = if by < 0.0 { -1.0 } else { 1.0 };
        let near = |s: &[V2]| {
            let most = s
                .iter()
                .copied()
                .max_by(|p, q| (side * on(*p, v)).total_cmp(&(side * on(*q, v))));
            most.ok_or("there is nothing to measure from")
        };
        let (p, q) = (near(a)?, near(b)?);
        let line = line.unwrap_or_else(|| {
            let furthest = (side * on(p, v)).max(side * on(q, v));
            side * furthest + by
        });
        // The drawn one goes level with the second point.
        let shift = line - on(q, v);
        self.take(
            &Dimension::Along {
                from: up(p),
                to: up(q),
                along: up(u),
                offset: up([v[0] * shift, v[1] * shift]),
            },
            out,
        );
        let (s, t) = (on(p, u), on(q, u));
        let text = figure((t - s).abs());
        let h = self.lettering;
        // Read from below or from the right.
        let mut angle = u[1].atan2(u[0]);
        if angle > FRAC_PI_2 + 1e-9 {
            angle -= std::f64::consts::PI;
        } else if angle <= -FRAC_PI_2 + 1e-9 {
            angle += std::f64::consts::PI;
        }
        let over = [-angle.sin(), angle.cos()];
        let w = width(&text, h);
        let mut mid = 0.5 * (s + t);
        if w > (t - s).abs() && w + 1.0 > (t - s).abs() + 4.0 * self.style.size {
            // Too wide to go over it: past its end.
            mid = s.max(t) + 2.0 * self.style.size + w / 2.0;
            let end = |m: f64| [u[0] * m + v[0] * line, u[1] * m + v[1] * line];
            out.line(
                LineKind::Dimension,
                [end(s.max(t) + 2.0 * self.style.size), end(mid + w / 2.0)],
            );
        }
        let at = [u[0] * mid + v[0] * line, u[1] * mid + v[1] * line];
        out.text(
            along(at, over, 0.3 * h),
            h,
            angle,
            text,
            LineKind::Dimension,
        );
        Ok(())
    }

    fn title_height(&self) -> f64 {
        match self.title.len() {
            0 => 0.0,
            n => (n / 2) as f64 * TITLE_ROW + 1.5 * TITLE_ROW,
        }
    }

    fn draw_border(&self, out: &mut Drawing) {
        let m = self.margin;
        let [w, h] = self.size;
        if m > 0.0 {
            out.ring(&[[m, m], [w - m, m], [w - m, h - m], [m, h - m]]);
        }
        // Two to a row below the first.
        if !self.title.is_empty() {
            let wide = TITLE_WIDE.min(w - 2.0 * m);
            let (left, top) = (w - m - wide, m + self.title_height());
            let mut boxes = vec![([left, top], wide, 1.5 * TITLE_ROW)];
            for i in 0..self.title.len() - 1 {
                let y = top - 1.5 * TITLE_ROW - (i / 2) as f64 * TITLE_ROW;
                let alone = i % 2 == 0 && i + 2 == self.title.len();
                let x = left + (i % 2) as f64 * wide / 2.0;
                boxes.push(([x, y], if alone { wide } else { wide / 2.0 }, TITLE_ROW));
            }
            for ((name, says), (at, w, h)) in self.title.iter().zip(boxes) {
                let [x, y] = at;
                out.ring(&[[x, y - h], [x + w, y - h], [x + w, y], [x, y]]);
                let small = 1.8;
                let at = [x + 1.5 + 0.55 * width(name, small), y - small - 0.8];
                out.text(at, small, 0.0, name.clone(), LineKind::Border);
                // Smaller where it would not fit.
                let size = 0.42 * h;
                let size = size.min(size * (w - 3.0) / width(says, size).max(1e-9));
                out.text(
                    [x + w / 2.0, y - h + 0.17 * h],
                    size,
                    0.0,
                    says.clone(),
                    LineKind::Border,
                );
            }
        }
        for t in &self.tables {
            self.draw_table(t, out);
        }
    }

    fn draw_table(&self, t: &SheetTable, out: &mut Drawing) {
        let row = 1.9 * self.lettering;
        for (i, r) in t.rows.iter().enumerate() {
            let y = t.at[1] - i as f64 * row;
            let mut x = t.at[0];
            for (k, w) in t.widths.iter().enumerate() {
                out.ring(&[[x, y - row], [x + w, y - row], [x + w, y], [x, y]]);
                if let Some(s) = r.get(k).filter(|s| !s.is_empty()) {
                    let h = self.lettering;
                    let h = h.min(h * (w - 1.5) / width(s, h).max(1e-9));
                    let at = [x + w / 2.0, y - 0.5 * row - 0.36 * h];
                    out.text(at, h, 0.0, s.clone(), LineKind::Border);
                }
                x += w;
            }
        }
    }
}

const TITLE_ROW: f64 = 9.0;
const TITLE_WIDE: f64 = 110.0;

impl From<Look> for Frame {
    fn from(l: Look) -> Frame {
        l.frame()
    }
}

/// A scale as a drawing says it: 2:1, 1:5.
fn ratio(scale: f64) -> String {
    let short = |v: f64| {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if scale >= 1.0 {
        format!("{}:1", short(scale))
    } else {
        format!("1:{}", short(1.0 / scale))
    }
}

/// About how wide text is drawn.
pub(super) fn width(s: &str, height: f64) -> f64 {
    0.64 * height * s.chars().count() as f64
}

/// The size of what is seen, without drawing it.
fn extent(shown: &[Shown], look: &Frame) -> V2 {
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    for s in shown {
        let (l, body) = (s.pose.undone(look), &s.part.body);
        let size = body
            .vertices()
            .iter()
            .flatten()
            .fold(0.0f64, |a, c| a.max(c.abs()));
        let (mesh, _, _) = body.tessellate_faces((1e-3 * size).max(1e-9));
        for (t, _) in super::snap::triangles(&mesh, &crate::math::Matrix4::identity()) {
            for p in t {
                let q = [v3::dot(p, l.x), v3::dot(p, l.y)];
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
    }
    // Where the origin is does not matter to a size, only that all share it.
    [0, 1].map(|k| (hi[k] - lo[k]).max(1e-9))
}

/// The largest of 1, 2, 5, 10 … to 1, or 1 to those, that is no more than
/// `most`.
fn usual_scale(most: f64) -> f64 {
    if !(most > 0.0 && most.is_finite()) {
        return 1.0;
    }
    let ten = 10f64.powf(most.log10().floor());
    // 1:2 is 5 tenths, 1:5 is 2.
    let steps = [10.0, 5.0, 2.0, 1.0];
    let k = steps.into_iter().find(|k| k * ten <= most * (1.0 + 1e-9));
    k.unwrap_or(1.0) * ten
}

fn up(p: V2) -> V3 {
    [p[0], p[1], 0.0]
}

fn down(p: V3) -> V2 {
    [p[0], p[1]]
}

fn along(p: V2, u: V2, by: f64) -> V2 {
    [p[0] + u[0] * by, p[1] + u[1] * by]
}

fn apart(a: V2, b: V2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn toward(a: V2, b: V2) -> Option<V2> {
    let l = apart(a, b);
    (l > 1e-9).then(|| [(b[0] - a[0]) / l, (b[1] - a[1]) / l])
}

fn mix(a: V2, b: V2, t: f64) -> V2 {
    [0, 1].map(|k| a[k] + (b[k] - a[k]) * t)
}

/// From where to where a line is in a circle, 0 at `a` and 1 at `b`.
fn chord(a: V2, b: V2, c: V2, r: f64) -> Option<(f64, f64)> {
    let l = apart(a, b);
    let u = toward(a, b)?;
    let d = [c[0] - a[0], c[1] - a[1]];
    let (near, off) = (d[0] * u[0] + d[1] * u[1], d[0] * u[1] - d[1] * u[0]);
    let half = (r * r - off * off).max(0.0).sqrt();
    let (s, t) = ((near - half).max(0.0) / l, (near + half).min(l) / l);
    (off.abs() < r && s < t).then_some((s, t))
}

/// What of a view is in a circle.
fn clipped(p: Projection, c: V2, r: f64) -> Projection {
    let mut out = Projection {
        bounds: Some((c.map(|c| c - r), c.map(|c| c + r))),
        ..Projection::default()
    };
    for l in &p.lines {
        let mut run: Vec<V2> = Vec::new();
        let mut done = |run: &mut Vec<V2>| {
            let points = std::mem::take(run);
            if points.len() > 1 {
                out.lines.push(ProjectedLine {
                    points,
                    ..l.clone()
                });
            }
        };
        for w in l.points.windows(2) {
            let Some((s, t)) = chord(w[0], w[1], c, r) else {
                done(&mut run);
                continue;
            };
            if s > 0.0 || run.is_empty() {
                done(&mut run);
                run.push(mix(w[0], w[1], s));
            }
            run.push(if t < 1.0 { mix(w[0], w[1], t) } else { w[1] });
            if t < 1.0 {
                done(&mut run);
            }
        }
        done(&mut run);
    }
    let cut = |a: V2, b: V2| chord(a, b, c, r).map(|(s, t)| [mix(a, b, s), mix(a, b, t)]);
    out.hatch = p.hatch.iter().filter_map(|h| cut(h[0], h[1])).collect();
    for a in p.axes {
        out.axes.extend(match a {
            Axis::End { at, radius, hidden } => {
                let room = r - apart(at, c);
                (room > 0.0).then_some(Axis::End {
                    at,
                    radius: radius.min(room),
                    hidden,
                })
            }
            Axis::Side { from, to, hidden } => {
                cut(from, to).map(|[from, to]| Axis::Side { from, to, hidden })
            }
        });
    }
    out
}

fn mean(p: &[V2]) -> V2 {
    let n = p.len().max(1) as f64;
    [0, 1].map(|k| p.iter().map(|p| p[k]).sum::<f64>() / n)
}

/// The way from one thing to another: square to a line if either is one.
fn across(a: &[V2], b: &[V2]) -> Result<V2, String> {
    for s in [a, b] {
        let far = s
            .iter()
            .copied()
            .max_by(|p, q| apart(*p, s[0]).total_cmp(&apart(*q, s[0])));
        if let Some(u) = far.and_then(|f| toward(s[0], f)) {
            let v = [-u[1], u[0]];
            let d = (b[0][0] - a[0][0]) * v[0] + (b[0][1] - a[0][1]) * v[1];
            return Ok(if d < 0.0 { [-v[0], -v[1]] } else { v });
        }
    }
    toward(a[0], b[0]).ok_or_else(|| "they fall on each other in this view".into())
}

fn the_edge(part: &Part, e: &EdgeRef) -> Result<usize, String> {
    match part.edges_of(e)[..] {
        [e] => Ok(e),
        [] => Err("the edge is gone".into()),
        _ => Err("there are several such edges".into()),
    }
}

/// An edge's two ends, if it is straight.
fn ends(part: &Part, edge: usize) -> Option<[V3; 2]> {
    let p = |v: &usize| part.body.vertices()[*v];
    let v = &part.body.edges()[edge].vertices;
    let (a, b) = (p(v.first()?), p(v.last()?));
    let d = v3::normalize(v3::sub(b, a))?;
    let off = |q: V3| v3::norm(v3::cross(v3::sub(q, a), d));
    v.iter()
        .all(|q| off(p(q)) <= 1e-9 * v3::dist(a, b))
        .then_some([a, b])
}

/// A straight edge on paper, seen at its true length.
fn straight(l: &Laid, s: &Shown, e: &EdgeRef) -> Result<(V2, V2), String> {
    let e = the_edge(s.part, e)?;
    let [a, b] = ends(s.part, e).ok_or("the edge is not straight")?;
    let ((p, near), (q, far)) = (l.point(s.pose.point(a)), l.point(s.pose.point(b)));
    if (near - far).abs() > 1e-6 * apart(p, q).max(1.0) {
        return Err("the edge is seen shortened in this view".into());
    }
    Ok((p, q))
}

/// A round edge on paper, seen square on.
fn round(l: &Laid, s: &Shown, e: &EdgeRef) -> Result<(V2, f64), String> {
    let e = the_edge(s.part, e)?;
    let v = &s.part.body.edges()[e].vertices;
    let p: Vec<V3> = v.iter().map(|&v| s.part.body.vertices()[v]).collect();
    let size = p.iter().map(|q| v3::dist(*q, p[0])).fold(0.0, f64::max);
    let (c, axis, r) = super::snap::circle_of(&p, 1e-6 * size).ok_or("the edge is not round")?;
    if v3::dot(s.pose.vector(axis), l.view.look.normal()).abs() < 1.0 - 1e-9 {
        return Err("the circle is not seen square on in this view".into());
    }
    Ok((l.point(s.pose.point(c)).0, r * l.view.scale))
}

/// The points on paper a dimension can start from.
fn spots(l: &Laid, s: &Shown, spot: &Spot) -> Result<Vec<V2>, String> {
    l.within(all_spots(l, s, spot)?)
}

fn all_spots(l: &Laid, s: &Shown, spot: &Spot) -> Result<Vec<V2>, String> {
    let part = s.part;
    let on = |p: V3| l.point(s.pose.point(p)).0;
    match spot {
        Spot::Corner(a, b) => {
            let [a, b] = [the_edge(part, a)?, the_edge(part, b)?];
            let edges = part.body.edges();
            let ends = |e: usize| [edges[e].vertices.first(), edges[e].vertices.last()];
            let one = ends(a)
                .into_iter()
                .flatten()
                .find(|v| ends(b).contains(&Some(v)));
            let v = one.ok_or("the edges do not meet")?;
            Ok(vec![on(part.body.vertices()[*v])])
        }
        Spot::At(Place::Edge(e)) => {
            if let Some(ends) = ends(part, the_edge(part, e)?) {
                return Ok(ends.map(on).to_vec());
            }
            Ok(vec![on(place(&Place::Edge(e.clone()), Some(part))?.origin)])
        }
        Spot::At(Place::Face(f)) => {
            if let Some(p) = flat_face(part, f)
                && v3::dot(s.pose.vector(p.1), l.view.look.normal()).abs() < 1e-9
            {
                return Ok(p.0.into_iter().map(on).collect());
            }
            Ok(vec![on(place(&Place::Face(f.clone()), Some(part))?.origin)])
        }
        Spot::At(p) => Ok(vec![on(place(p, Some(part))?.origin)]),
    }
}

/// A flat face's outline and its normal.
fn flat_face(part: &Part, f: &FaceRef) -> Option<(Vec<V3>, V3)> {
    let [f] = part.faces_of(f)[..] else {
        return None;
    };
    let face = &part.body.faces()[f];
    let Surface::Plane { normal, .. } = part.body.surfaces()[face.surface] else {
        return None;
    };
    let edges = face.edges.iter().map(|&e| &part.body.edges()[e]);
    let points = edges.flat_map(|e| &e.vertices);
    let points: Vec<V3> = points.map(|&v| part.body.vertices()[v]).collect();
    (!points.is_empty()).then_some((points, normal))
}

impl Drawing {
    fn line(&mut self, kind: LineKind, points: [V2; 2]) {
        self.lines.push(DrawnLine {
            kind,
            points: points.to_vec(),
            round: None,
        });
    }

    /// A box around something noted.
    pub(super) fn boxed(&mut self, [x, y]: V2, [w, h]: V2) {
        let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
        self.stroke(p.to_vec());
    }

    pub(super) fn stroke(&mut self, points: Vec<V2>) {
        self.lines.push(DrawnLine {
            kind: LineKind::Dimension,
            points,
            round: None,
        });
    }

    fn ring(&mut self, points: &[V2]) {
        let mut points = points.to_vec();
        points.push(points[0]);
        self.lines.push(DrawnLine {
            kind: LineKind::Border,
            points,
            round: None,
        });
    }

    pub(super) fn circle(&mut self, at: V2, radius: f64) {
        let on = |i: usize| {
            let a = (i % 48) as f64 * std::f64::consts::TAU / 48.0;
            along(at, [a.cos(), a.sin()], radius)
        };
        self.lines.push(DrawnLine {
            kind: LineKind::Dimension,
            points: (0..=48).map(on).collect(),
            round: Some((at, radius)),
        });
    }

    pub(super) fn arrow(&mut self, tip: V2, u: V2, size: f64) {
        let back = along(tip, u, -size);
        let v = [-u[1], u[0]];
        let half = 0.18 * size;
        self.arrows
            .push([tip, along(back, v, half), along(back, v, -half)]);
    }

    pub(super) fn text(&mut self, at: V2, height: f64, angle: f64, text: String, kind: LineKind) {
        if !text.is_empty() {
            self.texts.push(DrawnText {
                at,
                height,
                angle,
                text,
                kind,
            });
        }
    }

    /// The sheet at its true size, to be written as SVG or drawn as pixels.
    pub fn to_svg(&self) -> SvgDocument {
        let mut doc = SvgDocument::new(self.size[0], self.size[1], SvgUnit::Millimeters);
        let flip = |p: V2| [p[0], self.size[1] - p[1]];
        let black = [0, 0, 0];
        // The finer ones first, so that the outlines lie over them.
        for kind in LineKind::ALL.into_iter().rev() {
            let (_, wide, dashes, _) = kind.look();
            let mut style = SvgStyle::stroke(black, wide);
            if dashes != DxfLineType::Continuous {
                // Between round ends, so a little shorter.
                let d: Vec<f64> = dashes.lengths().iter().map(|d| d.abs()).collect();
                style = style.with_dash(&d);
                style.line_cap = Some(crate::exporters::SvgLineCap::Butt);
            }
            for l in self.lines.iter().filter(|l| l.kind == kind) {
                match l.circle() {
                    Some((c, r)) => doc.circle(flip(c), r, style.clone()),
                    None => {
                        let closed = l.points.len() > 3 && l.points.first() == l.points.last();
                        let n = l.points.len() - closed as usize;
                        let p: Vec<V2> = l.points[..n].iter().map(|&p| flip(p)).collect();
                        doc.polyline(&p, closed, style.clone());
                    }
                }
            }
        }
        for a in &self.arrows {
            doc.polyline(&a.map(flip), true, SvgStyle::fill(black));
        }
        for t in &self.texts {
            doc.children.push(SvgNode::Text {
                pos: flip(t.at),
                text: t.text.clone(),
                // Letters are as high as asked, the size being more.
                size: t.height * 1.37,
                anchor: SvgTextAnchor::Middle,
                rotation: -t.angle.to_degrees(),
                font_family: None,
                style: SvgStyle::fill(black),
            });
        }
        doc
    }

    pub fn to_pdf(&self) -> Vec<u8> {
        write_pdf(&self.to_svg())
    }

    /// The sheet in millimetres as DXF, a layer for each kind of line, its
    /// circles and arcs as such.
    pub fn to_dxf(&self) -> DxfDocument {
        let mut doc = DxfDocument::new(DxfUnits::Millimeters);
        for kind in LineKind::ALL {
            let (name, _, line_type, color) = kind.look();
            doc.layers.push(DxfLayer {
                name: name.into(),
                color,
                line_type,
            });
        }
        for l in &self.lines {
            let layer = l.kind.look().0;
            if let Some((c, r)) = l.circle() {
                doc.circle(layer, c, r);
            } else if let Some((c, r, from, to)) = l.arc() {
                doc.arc(layer, c, r, from.to_degrees(), to.to_degrees());
            } else if let [a, b] = l.points[..] {
                doc.line(layer, a, b);
            } else {
                let closed = l.points.len() > 3 && l.points.first() == l.points.last();
                let n = l.points.len() - closed as usize;
                doc.polyline_2d(layer, &l.points[..n], closed);
            }
        }
        for a in &self.arrows {
            doc.polyline_2d(LineKind::Dimension.look().0, a, true);
        }
        for t in &self.texts {
            doc.add(DxfEntity::Text {
                layer: t.kind.look().0.into(),
                at: up(t.at),
                height: t.height,
                angle: t.angle.to_degrees(),
                text: t.text.clone(),
            });
        }
        doc
    }
}

impl DrawnLine {
    /// The whole circle it is, if it is one.
    fn circle(&self) -> Option<(V2, f64)> {
        let (c, r) = self.round?;
        let whole = self.points.len() > 3
            && apart(self.points[0], self.points[self.points.len() - 1]) <= 1e-6 * r;
        whole.then_some((c, r))
    }

    /// The arc it is: its centre, radius, and from which angle to which,
    /// counter-clockwise.
    fn arc(&self) -> Option<(V2, f64, f64, f64)> {
        let (c, r) = self.round?;
        let n = self.points.len();
        if n < 3 {
            return None;
        }
        let at = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
        let step = |a: f64, b: f64| {
            let d = b - a;
            d - (d / std::f64::consts::TAU).round() * std::f64::consts::TAU
        };
        let swept: f64 = self
            .points
            .windows(2)
            .map(|w| step(at(w[0]), at(w[1])))
            .sum();
        let (a, b) = (at(self.points[0]), at(self.points[n - 1]));
        Some(if swept >= 0.0 {
            (c, r, a, b)
        } else {
            (c, r, b, a)
        })
    }
}
