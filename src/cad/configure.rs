//! One part in many sizes, from a table.

use super::history::{FeatureId, History, Part};
use super::CadError;
use crate::params::{ParamSource, Params};

/// What a column of a table sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Column {
    Param(String),
    /// Whether a feature is there.
    Feature(FeatureId),
}

/// What a row has in a column.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// Whatever it is without the table.
    Same,
    Value(f64),
    Expr(String),
    /// For a feature: there, or left out.
    On(bool),
}

impl From<f64> for Cell {
    fn from(v: f64) -> Cell {
        Cell::Value(v)
    }
}
impl From<bool> for Cell {
    fn from(v: bool) -> Cell {
        Cell::On(v)
    }
}
impl From<&str> for Cell {
    fn from(v: &str) -> Cell {
        Cell::Expr(v.into())
    }
}

/// A table of a part's sizes: a row for each, which sets parameters and leaves
/// features in or out.
///
/// ```
/// use threers::cad::{mass, Configurations, Feature, Frame, History, Sketch};
/// use threers::Params;
///
/// let mut s = Sketch::new();
/// let middle = s.point([0.0, 0.0]);
/// let rim = s.circle(middle, 5.0);
/// s.radius(rim, "d / 2");
/// let mut pin = History::new(1e-3);
/// let s = pin.add("outline", Feature::sketch(s, Frame::XY));
/// pin.add("pin", Feature::extrude(s, "l"));
///
/// let table = Configurations::from_csv("size, d, l\nsmall, 4, 20\nlarge, 10, 4 * d\n", &pin)?;
/// let sizes = table.build(&pin, &Params::new());
/// assert_eq!(sizes.len(), 2);
/// let large = sizes[1].1.as_ref().unwrap();
/// let volume = mass(&large.body, 1e-3).unwrap().volume;
/// assert!((volume / (std::f64::consts::PI * 25.0 * 40.0) - 1.0).abs() < 1e-3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Configurations {
    /// With what each is called.
    pub columns: Vec<(String, Column)>,
    /// By name, each with a cell for every column.
    pub rows: Vec<(String, Vec<Cell>)>,
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

impl Configurations {
    pub fn new() -> Configurations {
        Configurations::default()
    }

    pub fn param(mut self, name: &str) -> Configurations {
        self.columns.push((name.into(), Column::Param(name.into())));
        self
    }

    pub fn feature(mut self, name: &str, feature: FeatureId) -> Configurations {
        self.columns.push((name.into(), Column::Feature(feature)));
        self
    }

    /// Cells left off the end are [`Cell::Same`].
    pub fn row(mut self, name: &str, cells: impl IntoIterator<Item = Cell>) -> Configurations {
        self.rows.push((name.into(), cells.into_iter().collect()));
        self
    }

    /// The names of the rows.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.rows.iter().map(|r| r.0.as_str())
    }

    /// Makes a part and its parameters into one of the sizes. The part follows
    /// at its next rebuild.
    ///
    /// Only what the row says is set, so to go from one size to another where
    /// rows have empty cells, start again from the part as it was.
    pub fn apply(
        &self,
        row: &str,
        part: &mut History,
        params: &mut Params,
    ) -> Result<(), CadError> {
        let Some((_, cells)) = self.rows.iter().find(|r| r.0 == row) else {
            return fail(format!("the table has no row {row:?}"));
        };
        if cells.len() > self.columns.len() {
            return fail(format!(
                "row {row:?} has more cells than the table has columns"
            ));
        }
        for ((name, column), cell) in self.columns.iter().zip(cells) {
            let wrong = |m: &str| CadError(format!("{row:?}, {name:?}: {m}"));
            match (column, cell) {
                (_, Cell::Same) => {}
                (Column::Param(p), Cell::Value(v)) => {
                    params.set(p, *v).map_err(|e| wrong(&e.to_string()))?;
                }
                (Column::Param(p), Cell::Expr(e)) => {
                    params.set_expr(p, e).map_err(|e| wrong(&e.to_string()))?;
                }
                (Column::Feature(f), Cell::On(on)) => {
                    if !part.suppress(*f, !on) {
                        return Err(wrong("there is no such feature"));
                    }
                }
                (Column::Param(_), Cell::On(_)) => return Err(wrong("a size is a number")),
                (Column::Feature(_), _) => {
                    return Err(wrong("a feature is there or not: yes or no"));
                }
            }
        }
        let now = params.time();
        params.update(now).map_err(|e| CadError(e.to_string()))
    }

    /// Every size, with why where one cannot be made. What is given stays as
    /// it is.
    pub fn build(&self, part: &History, params: &Params) -> Vec<(String, Result<Part, CadError>)> {
        let one = |row: &str| {
            let (mut part, mut params) = (part.clone(), params.clone());
            self.apply(row, &mut part, &mut params)?;
            part.rebuild(&params)
                .cloned()
                .map_err(|e| CadError(e.to_string()))
        };
        self.names().map(|n| (n.to_string(), one(n))).collect()
    }

    /// Reads a table as spreadsheets write them: names of columns first, then
    /// a line for each size with its name in front. A column named as one of
    /// `part`'s features says yes or no; others are parameters, as numbers or
    /// expressions. Empty cells change nothing.
    pub fn from_csv(text: &str, part: &History) -> Result<Configurations, CadError> {
        let mut lines = records(text)?.into_iter();
        let Some(head) = lines.next() else {
            return fail("the table is empty");
        };
        let mut out = Configurations::new();
        for name in head.into_iter().skip(1) {
            let feature = part.features().find(|f| f.1 == name).map(|f| f.0);
            out = match feature {
                Some(f) => out.feature(&name, f),
                None if name.is_empty() => return fail("a column of the table has no name"),
                None => out.param(&name),
            };
        }
        for line in lines {
            let name = line.first().cloned().unwrap_or_default();
            if out.names().any(|n| n == name) {
                return fail(format!("the table has two rows {name:?}"));
            }
            if line.len() > out.columns.len() + 1 {
                return fail(format!(
                    "row {name:?} has more cells than the table has columns"
                ));
            }
            let cell = |(s, (_, c)): (&String, &(String, Column))| -> Result<Cell, CadError> {
                let low = s.to_ascii_lowercase();
                Ok(match c {
                    _ if s.is_empty() => Cell::Same,
                    Column::Param(_) => match s.parse::<f64>() {
                        Ok(v) if v.is_finite() => Cell::Value(v),
                        _ => Cell::Expr(s.clone()),
                    },
                    Column::Feature(_) => match low.as_str() {
                        "yes" | "on" | "true" | "1" | "x" => Cell::On(true),
                        "no" | "off" | "false" | "0" | "-" => Cell::On(false),
                        _ => return fail(format!("{name:?}: {s:?} is neither yes nor no")),
                    },
                })
            };
            let cells = line.iter().skip(1).zip(&out.columns).map(cell);
            let cells = cells.collect::<Result<Vec<_>, _>>()?;
            out.rows.push((name, cells));
        }
        Ok(out)
    }

    /// What [`from_csv`](Self::from_csv) reads.
    pub fn to_csv(&self) -> String {
        let quoted = |s: &str| match s.contains([',', '"', '\n', '\r']) {
            true => format!("\"{}\"", s.replace('"', "\"\"")),
            false => s.to_string(),
        };
        let mut out = String::from("name");
        for c in &self.columns {
            out += &format!(",{}", quoted(&c.0));
        }
        for (name, cells) in &self.rows {
            out += &format!("\n{}", quoted(name));
            for c in cells {
                out.push(',');
                match c {
                    Cell::Same => {}
                    Cell::Value(v) => out += &v.to_string(),
                    Cell::Expr(e) => out += &quoted(e),
                    Cell::On(on) => out += if *on { "yes" } else { "no" },
                }
            }
        }
        out.push('\n');
        out
    }

    /// The row that a part and its parameters are as, if there is one.
    pub fn current(&self, part: &History, params: &Params) -> Option<&str> {
        let is = |(column, cell): (&(String, Column), &Cell)| match (&column.1, cell) {
            (_, Cell::Same) => true,
            (Column::Param(p), Cell::Value(v)) => params.number(p) == Some(*v),
            (Column::Param(p), Cell::Expr(e)) => {
                matches!(params.source(p), Some(ParamSource::Expression(s)) if s == e)
            }
            (Column::Feature(f), Cell::On(on)) => part.is_suppressed(*f) == Some(!on),
            _ => false,
        };
        let row = self
            .rows
            .iter()
            .find(|r| self.columns.iter().zip(&r.1).all(is));
        row.map(|r| r.0.as_str())
    }
}

/// Comma-separated values, quoted where they hold commas or lines.
fn records(text: &str) -> Result<Vec<Vec<String>>, CadError> {
    let (mut out, mut line, mut cell) = (Vec::new(), Vec::new(), String::new());
    let mut it = text.chars().peekable();
    let (mut quoted, mut was) = (false, false);
    let end = |cell: &mut String, was: &mut bool, line: &mut Vec<String>| {
        let s = std::mem::take(cell);
        line.push(if *was { s } else { s.trim().to_string() });
        *was = false;
    };
    while let Some(c) = it.next() {
        match c {
            '"' if quoted => match it.next_if_eq(&'"') {
                Some(_) => cell.push('"'),
                None => quoted = false,
            },
            '"' if cell.trim().is_empty() => {
                cell.clear();
                (quoted, was) = (true, true);
            }
            ',' if !quoted => end(&mut cell, &mut was, &mut line),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                end(&mut cell, &mut was, &mut line);
                out.push(std::mem::take(&mut line));
            }
            // What is after a closing quote is only space.
            _ if was && !quoted => {}
            c => cell.push(c),
        }
    }
    if quoted {
        return fail("a quote in the table does not end");
    }
    if !cell.is_empty() || !line.is_empty() {
        end(&mut cell, &mut was, &mut line);
        out.push(line);
    }
    out.retain(|l| l.iter().any(|c| !c.is_empty()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{mass, Combine, Feature, Frame, Sketch};
    use super::*;
    use crate::brep::Body;

    #[test]
    fn rows_set_sizes_and_leave_features_out() {
        let mut h = History::new(1e-3);
        let body = Box::new(Body::cuboid([10.0, 10.0, 10.0]));
        let combine = Combine::Add;
        h.add("block", Feature::Solid { body, combine });
        let mut s = Sketch::new();
        s.polygon(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]);
        let s = h.add("square", Feature::sketch(s, Frame::XY.offset(5.0)));
        h.add("boss", Feature::extrude(s, "high"));
        let csv = "name,high,boss,note\n\"a, b\",2,yes,\nplain,,no,3 + 1\nbad,,maybe,";
        assert!(Configurations::from_csv(csv, &h)
            .unwrap_err()
            .0
            .contains("neither"));
        let csv = csv.replace("maybe", "on");
        let t = Configurations::from_csv(&csv, &h).unwrap();
        assert_eq!(Configurations::from_csv(&t.to_csv(), &h).unwrap(), t);
        let made = t.build(&h, &Params::new());
        let volume = |i: usize| {
            mass(&made[i].1.as_ref().unwrap().body, 1e-3)
                .unwrap()
                .volume
        };
        assert_eq!(made[0].0, "a, b");
        assert!((volume(0) - 1008.0).abs() < 1e-6);
        assert!((volume(1) - 1000.0).abs() < 1e-6);
        // Nothing gives its height.
        assert!(made[2].1.as_ref().unwrap_err().0.contains("boss"));
        let mut params = Params::new();
        t.apply("plain", &mut h, &mut params).unwrap();
        assert_eq!(t.current(&h, &params), Some("plain"));
        assert!(t.apply("none", &mut h, &mut params).is_err());
    }
}
