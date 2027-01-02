//! A sheet as JSON.

use super::dimension::DimensionStyle;
use super::marks::{Bead, Finish, Removal, Weld, WeldKind};
use super::save::*;
use super::save_assembly::{place, read_place};
use super::sheet::{Detail, Measure, Note, Section, Sheet, SheetTable, SheetView, Spot, ViewId};
use super::slots::Slots;
use super::tolerance::{Characteristic, Condition, Tolerance};
use super::CadError;
use crate::loaders::json::{self, Value};

pub(super) fn view(v: &SheetView) -> Value {
    let section = v.section.as_ref().map_or(Value::Null, |s| {
        let on = s.on.map_or(Value::Null, |v| plain(v.0));
        object([("name", Value::string(&s.name)), ("on", on)])
    });
    let detail = v.detail.as_ref().map_or(Value::Null, |d| {
        object([
            ("name", Value::string(&d.name)),
            ("of", plain(d.of.0)),
            ("part", index(d.part)),
            ("about", spot(&d.about)),
            ("radius", number(d.radius)),
        ])
    });
    object([
        ("look", frame(&v.look)),
        ("scale", number(v.scale)),
        ("at", numbers(&v.at)),
        ("hidden", Value::Bool(v.hidden)),
        ("smooth", Value::Bool(v.smooth)),
        ("section", section),
        ("detail", detail),
    ])
}

fn spot(s: &Spot) -> Value {
    match s {
        Spot::At(p) => object([("at", place(p))]),
        Spot::Corner(a, b) => object([("corner", list(&[a, b], |e| edge_ref(e)))]),
    }
}

fn measure(m: &Measure) -> Value {
    let two = |from: &Spot, to: &Spot, out: &f64| {
        object([
            ("from", spot(from)),
            ("to", spot(to)),
            ("out", number(*out)),
        ])
    };
    let round = |of, towards: &f64, out: &f64| {
        object([
            ("of", edge_ref(of)),
            ("towards", number(*towards)),
            ("out", number(*out)),
        ])
    };
    match m {
        Measure::Across { from, to, out } => object([("across", two(from, to, out))]),
        Measure::Up { from, to, out } => object([("up", two(from, to, out))]),
        Measure::Apart { from, to, out } => object([("apart", two(from, to, out))]),
        Measure::Length { of, out } => object([(
            "length",
            object([("of", edge_ref(of)), ("out", number(*out))]),
        )]),
        Measure::Diameter { of, towards, out } => object([("diameter", round(of, towards, out))]),
        Measure::Radius { of, towards, out } => object([("radius", round(of, towards, out))]),
        Measure::Angle { a, b, out } => object([(
            "angle",
            object([
                ("a", edge_ref(a)),
                ("b", edge_ref(b)),
                ("out", number(*out)),
            ]),
        )]),
    }
}

fn characteristic(c: Characteristic) -> &'static str {
    use Characteristic::*;
    match c {
        Straightness => "straightness",
        Flatness => "flatness",
        Circularity => "circularity",
        Cylindricity => "cylindricity",
        LineProfile => "line_profile",
        SurfaceProfile => "surface_profile",
        Angularity => "angularity",
        Perpendicularity => "perpendicularity",
        Parallelism => "parallelism",
        Position => "position",
        Concentricity => "concentricity",
        Symmetry => "symmetry",
        CircularRunout => "circular_runout",
        TotalRunout => "total_runout",
    }
}

fn condition(c: Condition) -> Value {
    match c {
        Condition::Any => Value::Null,
        Condition::Most => Value::string("most"),
        Condition::Least => Value::string("least"),
    }
}

fn tolerance(t: &Tolerance) -> Value {
    object([
        ("of", Value::string(characteristic(t.of))),
        ("zone", number(t.zone)),
        ("round", Value::Bool(t.round)),
        ("at", condition(t.condition)),
        (
            "datums",
            list(&t.datums, |(d, at)| {
                Value::Array(vec![Value::string(d), condition(*at)])
            }),
        ),
    ])
}

fn read_condition(v: &Value) -> Read<Condition> {
    match v {
        Value::Null => Ok(Condition::Any),
        v if v.as_str() == Some("most") => Ok(Condition::Most),
        v if v.as_str() == Some("least") => Ok(Condition::Least),
        v => Err(format!("{} is no condition", v.to_json())),
    }
}

fn read_tolerance(v: &Value) -> Read<Tolerance> {
    let of = get(v, "of")?.as_str();
    let mut all = Characteristic::ALL.into_iter();
    let datum = |v: &Value| match v.as_array().map(Vec::as_slice) {
        Some([name, at]) => Ok((read_text(name)?, read_condition(at)?)),
        _ => Err("a datum is a name and a condition".to_string()),
    };
    Ok(Tolerance {
        of: all
            .find(|c| of == Some(characteristic(*c)))
            .ok_or("there is no such tolerance")?,
        zone: read_number(get(v, "zone")?)?,
        round: read_bool(get(v, "round")?)?,
        condition: read_condition(v.get("at").unwrap_or(&Value::Null))?,
        datums: read_list(get(v, "datums")?, datum)?,
    })
}

const WELDS: [(WeldKind, &str); 10] = [
    (WeldKind::Fillet, "fillet"),
    (WeldKind::Square, "square"),
    (WeldKind::V, "v"),
    (WeldKind::Bevel, "bevel"),
    (WeldKind::U, "u"),
    (WeldKind::J, "j"),
    (WeldKind::Plug, "plug"),
    (WeldKind::Spot, "spot"),
    (WeldKind::Seam, "seam"),
    (WeldKind::Back, "back"),
];

const REMOVALS: [(Removal, &str); 3] = [
    (Removal::Any, "any"),
    (Removal::Needed, "needed"),
    (Removal::Barred, "barred"),
];

fn word<T: Copy + PartialEq>(all: &[(T, &'static str)], t: T) -> Value {
    let one = all.iter().find(|a| a.0 == t);
    Value::string(one.map_or("", |a| a.1))
}

fn read_word<T: Copy>(all: &[(T, &'static str)], v: &Value) -> Read<T> {
    let one = all.iter().find(|a| v.as_str() == Some(a.1));
    one.map(|a| a.0)
        .ok_or_else(|| format!("{} is not known", v.to_json()))
}

fn weld(w: &Weld) -> Value {
    let bead = |b: &Option<Bead>| {
        b.as_ref().map_or(Value::Null, |b| {
            object([
                ("kind", word(&WELDS, b.kind)),
                ("size", Value::string(&b.size)),
                ("length", Value::string(&b.length)),
            ])
        })
    };
    object([
        ("near", bead(&w.near)),
        ("far", bead(&w.far)),
        ("round", Value::Bool(w.round)),
        ("site", Value::Bool(w.site)),
        ("process", Value::string(&w.process)),
    ])
}

fn read_weld(v: &Value) -> Read<Weld> {
    let bead = |name: &str| {
        maybe(v, name, |v| {
            Ok(Bead {
                kind: read_word(&WELDS, get(v, "kind")?)?,
                size: read_text(get(v, "size")?)?,
                length: read_text(get(v, "length")?)?,
            })
        })
    };
    Ok(Weld {
        near: bead("near")?,
        far: bead("far")?,
        round: read_bool(get(v, "round")?)?,
        site: read_bool(get(v, "site")?)?,
        process: read_text(get(v, "process")?)?,
    })
}

pub(super) fn note(n: &Note) -> Value {
    match n {
        Note::Weld {
            view,
            part,
            to,
            by,
            weld: w,
        } => object([(
            "weld",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(to)),
                ("by", numbers(by)),
                ("weld", weld(w)),
            ]),
        )]),
        Note::Finish {
            view,
            part,
            on,
            by,
            finish: f,
        } => object([(
            "finish",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(on)),
                ("by", numbers(by)),
                ("removal", word(&REMOVALS, f.removal)),
                ("text", Value::string(&f.says)),
                ("lay", Value::string(&f.lay)),
                ("round", Value::Bool(f.round)),
            ]),
        )]),
        Note::Holes {
            view,
            part,
            from,
            at,
        } => object([(
            "holes",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(from)),
                ("by", numbers(at)),
            ]),
        )]),
        Note::Tolerance {
            view,
            part,
            to,
            by,
            frames,
        } => object([(
            "tolerance",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(to)),
                ("by", numbers(by)),
                ("frames", list(frames, tolerance)),
            ]),
        )]),
        Note::Datum {
            view,
            part,
            on,
            by,
            name,
        } => object([(
            "datum",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(on)),
                ("by", numbers(by)),
                ("text", Value::string(name)),
            ]),
        )]),
        Note::Dimension {
            view,
            parts,
            measure: m,
            text,
        } => object([(
            "dimension",
            object([
                ("view", plain(view.0)),
                ("parts", list(parts, |p| index(*p))),
                ("measure", measure(m)),
                ("text", Value::string(text)),
            ]),
        )]),
        Note::Leader {
            view,
            part,
            to,
            by,
            text,
            ringed,
        } => object([(
            "leader",
            object([
                ("view", plain(view.0)),
                ("part", index(*part)),
                ("to", spot(to)),
                ("by", numbers(by)),
                ("text", Value::string(text)),
                ("ringed", Value::Bool(*ringed)),
            ]),
        )]),
    }
}

fn read_text(v: &Value) -> Read<String> {
    let s = v.as_str().map(String::from);
    s.ok_or_else(|| "text was expected".into())
}

pub(super) fn read_view(v: &Value) -> Read<SheetView> {
    Ok(SheetView {
        look: read_frame(get(v, "look")?)?,
        scale: read_number(get(v, "scale")?)?,
        at: read_numbers(get(v, "at")?)?,
        hidden: read_bool(get(v, "hidden")?)?,
        smooth: read_bool(get(v, "smooth")?)?,
        section: maybe(v, "section", |s| {
            Ok(Section {
                name: read_text(get(s, "name")?)?,
                on: maybe(s, "on", |v| read_any(v).map(ViewId))?,
            })
        })?,
        detail: maybe(v, "detail", |d| {
            Ok(Detail {
                name: read_text(get(d, "name")?)?,
                of: ViewId(read_any(get(d, "of")?)?),
                part: read_index(get(d, "part")?, usize::MAX)?,
                about: read_spot(get(d, "about")?)?,
                radius: read_number(get(d, "radius")?)?,
            })
        })?,
    })
}

fn read_spot(v: &Value) -> Read<Spot> {
    match kind(v)? {
        ("at", v) => read_place(v).map(Spot::At),
        ("corner", v) => {
            let two = read_list(v, read_edge_ref)?.try_into();
            let [a, b] = two.map_err(|_| "a corner is of two edges")?;
            Ok(Spot::Corner(a, b))
        }
        (other, _) => Err(format!("{other:?} is nothing to measure from")),
    }
}

fn read_measure(v: &Value) -> Read<Measure> {
    let (name, v) = kind(v)?;
    let out = read_number(get(v, "out")?)?;
    let spot = |n: &str| read_spot(get(v, n)?);
    let edge = |n: &str| read_edge_ref(get(v, n)?);
    let towards = || read_number(get(v, "towards")?);
    Ok(match name {
        "across" | "up" | "apart" => {
            let (from, to) = (spot("from")?, spot("to")?);
            match name {
                "across" => Measure::Across { from, to, out },
                "up" => Measure::Up { from, to, out },
                _ => Measure::Apart { from, to, out },
            }
        }
        "length" => Measure::Length {
            of: edge("of")?,
            out,
        },
        "diameter" => Measure::Diameter {
            of: edge("of")?,
            towards: towards()?,
            out,
        },
        "radius" => Measure::Radius {
            of: edge("of")?,
            towards: towards()?,
            out,
        },
        "angle" => Measure::Angle {
            a: edge("a")?,
            b: edge("b")?,
            out,
        },
        other => return Err(format!("{other:?} is no measure")),
    })
}

pub(super) fn read_note(v: &Value, views: Option<&Slots<SheetView>>) -> Read<Note> {
    let (name, v) = kind(v)?;
    let view = ViewId(read_among(get(v, "view")?, views)?);
    let text = || read_text(get(v, "text")?);
    let part = |v: &Value| read_index(v, usize::MAX);
    match name {
        "dimension" => Ok(Note::Dimension {
            view,
            parts: read_list(get(v, "parts")?, part)?
                .try_into()
                .map_err(|_| "a dimension is of two parts")?,
            measure: read_measure(get(v, "measure")?)?,
            text: text()?,
        }),
        "leader" => Ok(Note::Leader {
            view,
            part: part(get(v, "part")?)?,
            to: read_spot(get(v, "to")?)?,
            by: read_numbers(get(v, "by")?)?,
            text: text()?,
            ringed: read_bool(get(v, "ringed")?)?,
        }),
        "tolerance" => Ok(Note::Tolerance {
            view,
            part: part(get(v, "part")?)?,
            to: read_spot(get(v, "to")?)?,
            by: read_numbers(get(v, "by")?)?,
            frames: read_list(get(v, "frames")?, read_tolerance)?,
        }),
        "weld" => Ok(Note::Weld {
            view,
            part: part(get(v, "part")?)?,
            to: read_spot(get(v, "to")?)?,
            by: read_numbers(get(v, "by")?)?,
            weld: read_weld(get(v, "weld")?)?,
        }),
        "finish" => Ok(Note::Finish {
            view,
            part: part(get(v, "part")?)?,
            on: read_spot(get(v, "to")?)?,
            by: read_numbers(get(v, "by")?)?,
            finish: Finish {
                removal: read_word(&REMOVALS, get(v, "removal")?)?,
                says: text()?,
                lay: read_text(get(v, "lay")?)?,
                round: read_bool(get(v, "round")?)?,
            },
        }),
        "holes" => Ok(Note::Holes {
            view,
            part: part(get(v, "part")?)?,
            from: read_spot(get(v, "to")?)?,
            at: read_numbers(get(v, "by")?)?,
        }),
        "datum" => Ok(Note::Datum {
            view,
            part: part(get(v, "part")?)?,
            on: read_spot(get(v, "to")?)?,
            by: read_numbers(get(v, "by")?)?,
            name: text()?,
        }),
        other => Err(format!("{other:?} is no note")),
    }
}

/// All but the views and the notes.
pub(super) fn settings(s: &Sheet) -> Vec<(&'static str, Value)> {
    let style = &s.style;
    let table = |t: &SheetTable| {
        object([
            ("at", numbers(&t.at)),
            ("widths", numbers(&t.widths)),
            ("rows", list(&t.rows, |r| list(r, |c| Value::string(c)))),
        ])
    };
    let title = |(a, b): &(String, String)| Value::Array(vec![Value::string(a), Value::string(b)]);
    vec![
        ("size", numbers(&s.size)),
        (
            "style",
            object([
                ("arrows", number(style.size)),
                ("decimals", index(style.decimals)),
                ("times", number(style.unit.0)),
                ("unit", Value::string(&style.unit.1)),
                ("trim", Value::Bool(style.trim)),
            ]),
        ),
        ("lettering", number(s.lettering)),
        ("margin", number(s.margin)),
        ("tolerance", number(s.tolerance)),
        ("title", list(&s.title, title)),
        ("tables", list(&s.tables, table)),
    ]
}

/// A sheet of these settings with nothing on it yet.
pub(super) fn read_settings(v: &Value) -> Read<Sheet> {
    let s = get(v, "style")?;
    let size = |n: &str| read_number(get(v, n)?);
    let table = |v: &Value| {
        Ok(SheetTable {
            at: read_numbers(get(v, "at")?)?,
            widths: read_list(get(v, "widths")?, read_number)?,
            rows: read_list(get(v, "rows")?, |r| read_list(r, read_text))?,
        })
    };
    let pair = |v: &Value| {
        let two = read_list(v, read_text)?.try_into();
        let [a, b]: [String; 2] = two.map_err(|_| "a title is a name and its text")?;
        Ok((a, b))
    };
    Ok(Sheet {
        size: read_numbers(get(v, "size")?)?,
        style: DimensionStyle {
            size: read_number(get(s, "arrows")?)?,
            // More say nothing, and some thousands stop the writer.
            decimals: read_index(get(s, "decimals")?, 31)?,
            unit: (read_number(get(s, "times")?)?, read_text(get(s, "unit")?)?),
            trim: read_bool(get(s, "trim")?)?,
        },
        lettering: size("lettering")?,
        margin: size("margin")?,
        tolerance: size("tolerance")?,
        title: read_list(get(v, "title")?, pair)?,
        tables: read_list(get(v, "tables")?, table)?,
        notes: Slots::default(),
        views: Slots::default(),
    })
}

impl Sheet {
    /// The sheet as JSON, without the parts it is of: save their
    /// [`History`](super::History) beside it.
    pub fn to_json(&self) -> String {
        let mut all = settings(self);
        all.extend([
            ("version", index(VERSION)),
            ("views", slots(&self.views, view)),
            ("notes", slots(&self.notes, note)),
        ]);
        let all = all.into_iter().map(|(n, v)| (n.into(), v));
        Value::Object(all.collect()).to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes, ids and all.
    pub fn from_json(src: &str) -> Result<Sheet, CadError> {
        let read = || -> Read<Sheet> {
            let v = json::parse(src)?;
            let version = read_index(get(&v, "version")?, usize::MAX)?;
            if version != VERSION {
                return Err(format!("version {version} is not one that is read here"));
            }
            let mut s = read_settings(&v)?;
            s.views = read_slots(get(&v, "views")?, read_view)?;
            s.notes = read_slots(get(&v, "notes")?, |n| read_note(n, Some(&s.views)))?;
            Ok(s)
        };
        read().map_err(CadError)
    }
}
