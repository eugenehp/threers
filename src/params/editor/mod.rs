//! A keyframe editor: every animated parameter's keys along a timeline, and
//! the same keys as curves whose handles can be dragged.
//!
//! [`KeyEditor`] is the editor's state and what it does with input; it knows
//! nothing of windows. A host feeds it pointer, wheel, pinch and key events
//! in its own pixels, calls [`tick`](KeyEditor::tick) each frame, draws it
//! with `build` (the `ui` feature) when [`needs_redraw`](KeyEditor::needs_redraw),
//! and applies its [`params`](KeyEditor::params) to the scene when
//! [`take_changed`](KeyEditor::take_changed).
//!
//! What it does:
//!
//! - keys dragged in time, alone or several, onto frames ([`fps`](KeyEditor::fps))
//!   unless Alt is held; Shift or a drag over empty space selects more;
//! - G shows the selected tracks' curves, where a key moves in value too and
//!   its handles shape the way to and from it;
//! - a double click on a track puts a key there, and K one at the playhead;
//!   ⌫ deletes, ⌘C and ⌘V copy keys to the playhead, ⌘A selects all;
//! - H, L, S and B make the selected keys hold, go straight, smooth or by
//!   handles to the next;
//! - Space plays and stops, the arrows step a frame, `,` and `.` go from key
//!   to key, F shows everything; ⌘Z and ⇧⌘Z undo and redo;
//! - the wheel scrolls, with ⌘ (or a pinch) it zooms.

#[cfg(test)]
mod tests;
#[cfg(feature = "ui")]
mod view;

use super::{Ease, Key, Keys, ParamSource, ParamValue, Params};
use std::collections::BTreeSet;

/// The track names' column.
pub const NAMES: f32 = 170.0;
/// The time ruler across the top.
pub const RULER: f32 = 26.0;
/// One track.
pub const ROW: f32 = 24.0;
/// How near a key or a handle the pointer must be to take it.
const REACH: f32 = 7.0;
/// Undo steps kept.
const UNDO_DEPTH: usize = 200;

/// Keyboard modifiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// ⌘ on a Mac.
    pub meta: bool,
}

impl Mods {
    fn command(&self) -> bool {
        self.meta || self.ctrl
    }
}

/// How the keys are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// A row a track, a mark a key.
    #[default]
    Sheet,
    /// The selected tracks' values as curves over time.
    Graph,
}

/// A key, by its track and its time: no two of a track's are at one time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyRef {
    pub track: String,
    time: Time,
}

impl KeyRef {
    pub fn new(track: &str, time: f64) -> Self {
        Self {
            track: track.into(),
            time: Time(time),
        }
    }

    pub fn time(&self) -> f64 {
        self.time.0
    }
}

/// Seconds, with an order.
#[derive(Debug, Clone, Copy)]
struct Time(f64);
impl PartialEq for Time {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}
impl Eq for Time {}
impl PartialOrd for Time {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Time {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// What is under a point.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Ruler,
    /// A track's name.
    Name(String),
    Key {
        key: KeyRef,
        component: usize,
    },
    /// The handle leaving a key, or (`arriving`) the one coming to the next.
    Handle {
        key: KeyRef,
        component: usize,
        arriving: bool,
    },
    /// Beside the keys of a track, at a time.
    Track(String, f64),
    Empty,
}

#[derive(Debug, Clone)]
enum Drag {
    Scrub,
    Pan([f32; 2]),
    Keys {
        grabbed: KeyRef,
        /// The value under the pointer when it went down.
        value: f64,
        start: [f32; 2],
        tracks: Vec<(String, Keys)>,
        selection: BTreeSet<KeyRef>,
        moved: bool,
    },
    Handle {
        key: KeyRef,
        component: usize,
        arriving: bool,
        moved: bool,
    },
    Box {
        from: [f32; 2],
        to: [f32; 2],
        before: BTreeSet<KeyRef>,
    },
}

#[derive(Debug, Clone)]
struct Snapshot {
    tracks: Vec<(String, Keys)>,
    selection: BTreeSet<KeyRef>,
}

/// The editor (see the [module docs](self)).
#[derive(Debug, Clone)]
pub struct KeyEditor {
    /// The parameters being edited; the ones with keys are its tracks.
    pub params: Params,
    pub selection: BTreeSet<KeyRef>,
    /// Tracks chosen by name: those the graph shows, and K puts keys on.
    pub tracks: BTreeSet<String>,
    pub view: View,
    pub viewport: [f32; 2],
    /// Seconds at the playhead.
    pub time: f64,
    pub playing: bool,
    /// Frames a second, which keys and the playhead keep to. 0 for none.
    pub fps: f64,
    /// Seconds at the left of the keys, and pixels to a second.
    pub start: f64,
    pub scale: f64,
    /// The graph's value at its middle, and pixels to a unit.
    pub level: f64,
    pub rise: f64,
    /// Rows scrolled off the top, in pixels.
    pub scroll: f32,
    drag: Option<Drag>,
    clipboard: Vec<(String, Key)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    changed: bool,
    redraw: bool,
}

/// The numbers of a value a graph can show and change.
pub fn curves(v: &ParamValue) -> usize {
    match v {
        ParamValue::Number(_) => 1,
        ParamValue::Vector(_) | ParamValue::Color(_) => 3,
        ParamValue::Bool(_) | ParamValue::Rotation(_) => 0,
    }
}

/// One number of a value, a plain number being its own first.
fn nth(v: &ParamValue, i: usize) -> Option<f64> {
    v.components().get(i).copied()
}

impl KeyEditor {
    pub fn new(params: Params) -> Self {
        let mut e = Self {
            params,
            selection: BTreeSet::new(),
            tracks: BTreeSet::new(),
            view: View::Sheet,
            viewport: [800.0, 300.0],
            time: 0.0,
            playing: false,
            fps: 30.0,
            start: 0.0,
            scale: 100.0,
            level: 0.0,
            rise: 50.0,
            scroll: 0.0,
            drag: None,
            clipboard: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            changed: true,
            redraw: true,
        };
        let _ = e.params.update(0.0);
        e.fit();
        e
    }

    /// The parameters with keys, in their own order.
    pub fn rows(&self) -> Vec<String> {
        self.params
            .names()
            .filter(|n| self.keys(n).is_some())
            .map(str::to_string)
            .collect()
    }

    pub fn keys(&self, track: &str) -> Option<&Keys> {
        match self.params.source(track)? {
            ParamSource::Keys(k) => Some(k),
            _ => None,
        }
    }

    fn key_at(&self, r: &KeyRef) -> Option<(usize, &Key)> {
        let k = self.keys(&r.track)?.keys();
        let i = k.iter().position(|k| k.time == r.time())?;
        Some((i, &k[i]))
    }

    /// The tracks the graph shows: those chosen, or those with chosen keys,
    /// or all.
    pub fn graphed(&self) -> Vec<String> {
        let rows = self.rows();
        let chosen =
            |n: &String| self.tracks.contains(n) || self.selection.iter().any(|k| k.track == *n);
        if rows.iter().any(&chosen) {
            rows.into_iter().filter(chosen).collect()
        } else {
            rows
        }
    }

    // -- places ------------------------------------------------------------

    pub fn x_of(&self, time: f64) -> f32 {
        NAMES + ((time - self.start) * self.scale) as f32
    }

    pub fn time_at(&self, x: f32) -> f64 {
        self.start + (x - NAMES) as f64 / self.scale
    }

    pub fn y_of(&self, value: f64) -> f32 {
        let middle = RULER + (self.viewport[1] - RULER) / 2.0;
        middle - ((value - self.level) * self.rise) as f32
    }

    pub fn value_at(&self, y: f32) -> f64 {
        let middle = RULER + (self.viewport[1] - RULER) / 2.0;
        self.level + (middle - y) as f64 / self.rise
    }

    /// The top of a row of the sheet.
    pub fn row_y(&self, row: usize) -> f32 {
        RULER + row as f32 * ROW - self.scroll
    }

    /// Where a key is drawn.
    pub fn place(&self, key: &KeyRef, component: usize) -> Option<[f32; 2]> {
        let (_, k) = self.key_at(key)?;
        let y = match self.view {
            View::Sheet => {
                self.row_y(self.rows().iter().position(|r| *r == key.track)?) + ROW / 2.0
            }
            View::Graph => self.y_of(nth(&k.value, component)?),
        };
        Some([self.x_of(k.time), y])
    }

    /// Where the two handles between a key and the next are drawn, if the
    /// way there is by handles.
    pub fn handles(&self, key: &KeyRef, component: usize) -> Option<[[f32; 2]; 2]> {
        let (i, k) = self.key_at(key)?;
        let next = self.keys(&key.track)?.keys().get(i + 1)?;
        let Ease::Bezier(x1, y1, x2, y2) = k.ease else {
            return None;
        };
        if component >= curves(&k.value) {
            return None;
        }
        let (a, b) = (nth(&k.value, component)?, nth(&next.value, component)?);
        let at = |x: f64, y: f64| {
            [
                self.x_of(k.time + (next.time - k.time) * x),
                self.y_of(a + (b - a) * y),
            ]
        };
        Some([at(x1, y1), at(x2, y2)])
    }

    /// What is at a point of the editor.
    pub fn hit(&self, p: [f32; 2]) -> Hit {
        let rows = self.rows();
        if p[0] < NAMES {
            let row = ((p[1] - RULER + self.scroll) / ROW).floor();
            return match rows.get(row.max(0.0) as usize) {
                Some(n) if p[1] >= RULER && row >= 0.0 => Hit::Name(n.clone()),
                _ => Hit::Empty,
            };
        }
        if p[1] < RULER {
            return Hit::Ruler;
        }
        let near = |q: [f32; 2]| (q[0] - p[0]).hypot(q[1] - p[1]);
        let mut best: Option<(f32, Hit)> = None;
        let mut offer = |d: f32, h: Hit| {
            if d <= REACH && best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((d, h));
            }
        };
        let shown = match self.view {
            View::Sheet => rows.clone(),
            View::Graph => self.graphed(),
        };
        for n in &shown {
            for k in self.keys(n).into_iter().flat_map(Keys::keys) {
                let key = KeyRef::new(n, k.time);
                let count = match self.view {
                    View::Sheet => 1,
                    View::Graph => curves(&k.value),
                };
                for component in 0..count {
                    if let Some(q) = self.place(&key, component) {
                        let hit = Hit::Key {
                            key: key.clone(),
                            component,
                        };
                        offer(near(q), hit);
                    }
                    if self.view == View::Graph
                        && let Some(h) = self.handles(&key, component)
                    {
                        for (q, arriving) in h.into_iter().zip([false, true]) {
                            // Under a key, the key is meant.
                            let hit = Hit::Handle {
                                key: key.clone(),
                                component,
                                arriving,
                            };
                            offer(near(q) + 0.5, hit);
                        }
                    }
                }
            }
        }
        if let Some((_, h)) = best {
            return h;
        }
        if self.view == View::Sheet {
            let row = ((p[1] - RULER + self.scroll) / ROW).floor();
            if let Some(n) = rows.get(row as usize) {
                return Hit::Track(n.clone(), self.time_at(p[0]));
            }
        } else if let [one] = shown.as_slice() {
            return Hit::Track(one.clone(), self.time_at(p[0]));
        }
        Hit::Empty
    }

    /// The box being dragged over keys: two corners.
    pub fn selecting(&self) -> Option<([f32; 2], [f32; 2])> {
        match &self.drag {
            Some(Drag::Box { from, to, .. }) => Some((*from, *to)),
            _ => None,
        }
    }

    // -- state -------------------------------------------------------------

    /// Whether the parameters' values may be other than when last asked: the
    /// keys changed, or the time.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn needs_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        self.viewport = [width, height];
        self.redraw = true;
    }

    fn touched(&mut self) {
        let _ = self.params.update(self.time);
        self.changed = true;
        self.redraw = true;
    }

    /// Puts the playhead at a time.
    pub fn seek(&mut self, time: f64) {
        if time.is_finite() {
            self.time = time.max(0.0);
            self.touched();
        }
    }

    /// Moves the playhead on by `dt` seconds while playing, round again from
    /// the last key.
    pub fn tick(&mut self, dt: f64) {
        if !self.playing {
            return;
        }
        let end = self.end();
        let t = self.time + dt;
        self.seek(if end > 0.0 && t > end { t % end } else { t });
    }

    /// The last key's time.
    pub fn end(&self) -> f64 {
        self.rows()
            .iter()
            .filter_map(|n| Some(self.keys(n)?.keys().last()?.time))
            .fold(0.0, f64::max)
    }

    fn on_frame(&self, t: f64) -> f64 {
        if self.fps > 0.0 {
            (t * self.fps).round() / self.fps
        } else {
            t
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            tracks: self
                .rows()
                .into_iter()
                .map(|n| (n.clone(), self.keys(&n).cloned().unwrap_or_default()))
                .collect(),
            selection: self.selection.clone(),
        }
    }

    /// Remembers how things are, before a change.
    fn remember(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, s: Snapshot) {
        for (n, k) in s.tracks {
            let _ = self.params.set_keys(&n, k);
        }
        self.selection = s.selection;
        self.drag = None;
        self.touched();
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
        }
    }

    // -- edits -------------------------------------------------------------

    /// Puts a key on a track, its value what the track has there: the curve
    /// keeps passing through it.
    pub fn add_key(&mut self, track: &str, time: f64) -> Option<KeyRef> {
        let mut keys = self.keys(track)?.clone();
        let value = keys.sample(time)?;
        if !time.is_finite() || keys.keys().iter().any(|k| k.time == time) {
            return None;
        }
        let at = keys.keys().partition_point(|k| k.time < time);
        let ease = match at.checked_sub(1).map(|i| keys.keys()[i].ease) {
            // Half of a curve is not the same curve.
            None | Some(Ease::Bezier(..) | Ease::Curve(_)) => Ease::Smooth,
            Some(e) => e,
        };
        keys.insert(Key { time, value, ease });
        self.remember();
        self.put(track, keys);
        let r = KeyRef::new(track, time);
        self.selection = [r.clone()].into();
        self.touched();
        Some(r)
    }

    fn put(&mut self, track: &str, keys: Keys) {
        // A track with no keys is no track: its last stays.
        if !keys.is_empty() {
            let _ = self.params.set_keys(track, keys);
        }
    }

    /// Changes every selected key in place.
    fn each_selected(&mut self, f: impl Fn(&mut Key, Option<&Key>)) {
        if self.selection.is_empty() {
            return;
        }
        self.remember();
        for n in self.rows() {
            let Some(old) = self.keys(&n) else { continue };
            let mut keys = old.clone();
            for (i, k) in old.keys().iter().enumerate() {
                if self.selection.contains(&KeyRef::new(&n, k.time)) {
                    let mut k = *k;
                    f(&mut k, old.keys().get(i + 1));
                    keys.insert(k);
                }
            }
            self.put(&n, keys);
        }
        self.touched();
    }

    /// How the selected keys go to the next. [`Ease::Bezier`] keeps the shape
    /// the way there has, as nearly as handles can.
    pub fn set_ease(&mut self, ease: Ease) {
        if matches!(ease, Ease::Bezier(..)) {
            let shapes: Vec<(KeyRef, Ease)> = self
                .selection
                .iter()
                .filter_map(|r| Some((r.clone(), self.as_handles(r)?)))
                .collect();
            if shapes.is_empty() {
                return;
            }
            self.remember();
            for (r, e) in shapes {
                self.ease_key(&r, e);
            }
            self.touched();
        } else {
            self.each_selected(|k, _| k.ease = ease);
        }
    }

    fn ease_key(&mut self, r: &KeyRef, ease: Ease) {
        let Some((_, k)) = self.key_at(r) else { return };
        let k = Key { ease, ..*k };
        if let Some(mut keys) = self.keys(&r.track).cloned() {
            keys.insert(k);
            self.put(&r.track, keys);
        }
    }

    /// The handles nearest the way a key goes to the next now: those with
    /// its slopes at both ends.
    fn as_handles(&self, r: &KeyRef) -> Option<Ease> {
        let (i, k) = self.key_at(r)?;
        if matches!(k.ease, Ease::Bezier(..)) {
            return Some(k.ease);
        }
        let keys = self.keys(&r.track)?;
        let next = keys.keys().get(i + 1)?;
        let n = curves(&k.value);
        // Along the number that changes most.
        let (c, rise) = (0..n)
            .map(|c| {
                let d = nth(&next.value, c).unwrap_or(0.0) - nth(&k.value, c).unwrap_or(0.0);
                (c, d)
            })
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .filter(|d| d.1 != 0.0)
            .unwrap_or((0, 0.0));
        let third = 1.0 / 3.0;
        if rise == 0.0 {
            return Some(Ease::Bezier(third, third, 2.0 * third, 2.0 * third));
        }
        let span = next.time - k.time;
        let share = |t: f64| {
            let v = keys.sample(k.time + span * t).and_then(|v| nth(&v, c));
            v.map_or(t, |v| (v - nth(&k.value, c).unwrap_or(0.0)) / rise)
        };
        let d = 1e-4;
        Some(Ease::Bezier(
            third,
            share(d) / d * third,
            2.0 * third,
            1.0 - (1.0 - share(1.0 - d)) / d * third,
        ))
    }

    /// Sets one number of the selected keys.
    pub fn set_value(&mut self, component: usize, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.each_selected(|k, _| {
            if component < curves(&k.value) {
                let mut c = k.value.components().to_vec();
                c[component] = value;
                k.value = k.value.with_components(&c);
            }
        });
    }

    /// Deletes the selected keys; a track keeps its last one.
    pub fn delete_selected(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.remember();
        for n in self.rows() {
            let Some(mut keys) = self.keys(&n).cloned() else {
                continue;
            };
            for i in (0..keys.keys().len()).rev() {
                let chosen = self
                    .selection
                    .contains(&KeyRef::new(&n, keys.keys()[i].time));
                if chosen && keys.keys().len() > 1 {
                    keys.remove(i);
                }
            }
            self.put(&n, keys);
        }
        self.selection.clear();
        self.touched();
    }

    pub fn select_all(&mut self) {
        self.selection = self
            .rows()
            .iter()
            .flat_map(|n| {
                self.keys(n)
                    .into_iter()
                    .flat_map(Keys::keys)
                    .map(move |k| KeyRef::new(n, k.time))
            })
            .collect();
        self.redraw = true;
    }

    /// Takes the selected keys to paste; how many.
    pub fn copy(&mut self) -> usize {
        self.clipboard = self
            .selection
            .iter()
            .filter_map(|r| Some((r.track.clone(), *self.key_at(r)?.1)))
            .collect();
        self.clipboard.len()
    }

    /// Puts copied keys back on their tracks, the first at the playhead.
    pub fn paste(&mut self) {
        let Some(first) = self
            .clipboard
            .iter()
            .map(|c| c.1.time)
            .min_by(f64::total_cmp)
        else {
            return;
        };
        self.remember();
        self.selection.clear();
        for (n, k) in self.clipboard.clone() {
            let Some(mut keys) = self.keys(&n).cloned() else {
                continue;
            };
            let time = self.time + k.time - first;
            keys.insert(Key { time, ..k });
            self.put(&n, keys);
            self.selection.insert(KeyRef::new(&n, time));
        }
        self.touched();
    }

    /// Moves the selected keys in time and, in the graph, value.
    pub fn move_selected(&mut self, seconds: f64, value: f64) {
        self.remember();
        let tracks = self.snapshot().tracks;
        let selection = self.selection.clone();
        self.shift(&tracks, &selection, seconds, value);
    }

    /// The tracks as they were, but for the selected keys, moved. None goes
    /// before the start; one that lands on another takes its place.
    fn shift(
        &mut self,
        tracks: &[(String, Keys)],
        selection: &BTreeSet<KeyRef>,
        seconds: f64,
        value: f64,
    ) {
        if !(seconds.is_finite() && value.is_finite()) {
            return;
        }
        let first = selection.iter().map(KeyRef::time).fold(f64::MAX, f64::min);
        let seconds = seconds.max(-first.max(0.0));
        self.selection.clear();
        for (n, old) in tracks {
            let chosen = |k: &Key| selection.contains(&KeyRef::new(n, k.time));
            if !old.keys().iter().any(chosen) {
                continue;
            }
            let mut keys = Keys::new().before(old.before).after(old.after);
            for k in old.keys().iter().filter(|k| !chosen(k)) {
                keys.insert(*k);
            }
            for k in old.keys().iter().filter(|k| chosen(k)) {
                let c: Vec<f64> = k.value.components().iter().map(|c| c + value).collect();
                let time = k.time + seconds;
                keys.insert(Key {
                    time,
                    value: if value != 0.0 && curves(&k.value) > 0 {
                        k.value.with_components(&c)
                    } else {
                        k.value
                    },
                    ease: k.ease,
                });
                self.selection.insert(KeyRef::new(n, time));
            }
            self.put(n, keys);
        }
        self.touched();
    }

    /// Shows every key, and in the graph every value.
    pub fn fit(&mut self) {
        let width = (self.viewport[0] - NAMES - 40.0).max(10.0) as f64;
        let end = self.end();
        self.scale = (width / if end > 0.0 { end } else { 5.0 }).clamp(1e-3, 1e5);
        self.start = -20.0 / self.scale;
        self.scroll = 0.0;
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for n in self.graphed() {
            let Some(keys) = self.keys(&n) else { continue };
            let span = keys.keys().last().map_or(0.0, |k| k.time);
            // Between the keys too, where curves pass beyond them.
            for i in 0..=200 {
                let Some(v) = keys.sample(span * i as f64 / 200.0) else {
                    continue;
                };
                for c in &v.components()[..curves(&v)] {
                    lo = lo.min(*c);
                    hi = hi.max(*c);
                }
            }
        }
        if lo <= hi {
            self.level = (lo + hi) / 2.0;
            let height = (self.viewport[1] - RULER - 60.0).max(10.0) as f64;
            let span = if hi > lo { hi - lo } else { 1.0 };
            self.rise = (height / span).clamp(1e-9, 1e9);
        }
        self.redraw = true;
    }

    // -- input -------------------------------------------------------------

    /// A press at `(x, y)`; `clicks` 2 for a double click.
    pub fn pointer_down(&mut self, x: f32, y: f32, clicks: u32, mods: Mods) {
        self.redraw = true;
        let p = [x, y];
        match self.hit(p) {
            Hit::Ruler => {
                self.drag = Some(Drag::Scrub);
                self.seek(self.on_frame(self.time_at(x)));
            }
            Hit::Name(n) => {
                if !mods.shift {
                    let only = self.tracks.len() == 1 && self.tracks.contains(&n);
                    self.tracks.clear();
                    if !only {
                        self.tracks.insert(n);
                    }
                } else if !self.tracks.remove(&n) {
                    self.tracks.insert(n);
                }
            }
            Hit::Key { key, .. } => {
                if mods.shift {
                    if !self.selection.remove(&key) {
                        self.selection.insert(key);
                    }
                    return;
                }
                if !self.selection.contains(&key) {
                    self.selection = [key.clone()].into();
                }
                self.drag = Some(Drag::Keys {
                    grabbed: key,
                    value: self.value_at(y),
                    start: p,
                    tracks: self.snapshot().tracks,
                    selection: self.selection.clone(),
                    moved: false,
                });
            }
            Hit::Handle {
                key,
                component,
                arriving,
            } => {
                self.drag = Some(Drag::Handle {
                    key,
                    component,
                    arriving,
                    moved: false,
                })
            }
            Hit::Track(n, t) if clicks >= 2 => {
                self.add_key(&n, self.on_frame(t).max(0.0));
            }
            Hit::Track(..) | Hit::Empty if mods.alt => self.drag = Some(Drag::Pan(p)),
            Hit::Track(..) | Hit::Empty => {
                if !mods.shift {
                    self.selection.clear();
                }
                self.drag = Some(Drag::Box {
                    from: p,
                    to: p,
                    before: self.selection.clone(),
                });
            }
        }
    }

    pub fn pointer_move(&mut self, x: f32, y: f32, mods: Mods) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        self.redraw = true;
        match &mut drag {
            Drag::Scrub => self.seek(self.on_frame(self.time_at(x))),
            Drag::Pan(last) => {
                self.scroll_by(last[0] - x, last[1] - y);
                *last = [x, y];
            }
            Drag::Keys {
                grabbed,
                value,
                start,
                tracks,
                selection,
                moved,
            } => {
                // A press that only trembles moves nothing.
                if !*moved && (x - start[0]).hypot(y - start[1]) < 3.0 {
                    self.drag = Some(drag);
                    return;
                }
                if !*moved {
                    self.remember();
                    *moved = true;
                }
                let t = grabbed.time() + (x - start[0]) as f64 / self.scale;
                let t = if mods.alt { t } else { self.on_frame(t) };
                let mut dt = t - grabbed.time();
                let mut dv = match self.view {
                    View::Sheet => 0.0,
                    View::Graph => self.value_at(y) - *value,
                };
                // Shift keeps to the way that has gone further.
                if mods.shift && self.view == View::Graph {
                    if (x - start[0]).abs() >= (y - start[1]).abs() {
                        dv = 0.0;
                    } else {
                        dt = 0.0;
                    }
                }
                let (tracks, selection) = (tracks.clone(), selection.clone());
                self.shift(&tracks, &selection, dt, dv);
            }
            Drag::Handle {
                key,
                component,
                arriving,
                moved,
            } => {
                if !*moved {
                    self.remember();
                    *moved = true;
                }
                self.pull(&key.clone(), *component, *arriving, [x, y]);
            }
            Drag::Box { from, to, before } => {
                *to = [x, y];
                let (a, b) = (*from, *to);
                let mut chosen = before.clone();
                let inside =
                    |q: [f32; 2]| (0..2).all(|k| q[k] >= a[k].min(b[k]) && q[k] <= a[k].max(b[k]));
                let shown = match self.view {
                    View::Sheet => self.rows(),
                    View::Graph => self.graphed(),
                };
                for n in shown {
                    for k in self.keys(&n).into_iter().flat_map(Keys::keys) {
                        let r = KeyRef::new(&n, k.time);
                        let count = match self.view {
                            View::Sheet => 1,
                            View::Graph => curves(&k.value),
                        };
                        if (0..count).any(|c| self.place(&r, c).is_some_and(inside)) {
                            chosen.insert(r);
                        }
                    }
                }
                self.selection = chosen;
            }
        }
        self.drag = Some(drag);
    }

    /// Brings a handle to a point: its time held between the two keys, its
    /// value wherever.
    fn pull(&mut self, key: &KeyRef, component: usize, arriving: bool, p: [f32; 2]) {
        let Some((i, k)) = self.key_at(key) else {
            return;
        };
        let Some(next) = self.keys(&key.track).and_then(|k| k.keys().get(i + 1)) else {
            return;
        };
        let Ease::Bezier(x1, y1, x2, y2) = k.ease else {
            return;
        };
        let x = ((self.time_at(p[0]) - k.time) / (next.time - k.time)).clamp(0.0, 1.0);
        let (Some(a), Some(b)) = (nth(&k.value, component), nth(&next.value, component)) else {
            return;
        };
        // Between equal values a handle has no height to give.
        let y = |old: f64| {
            if a == b {
                old
            } else {
                (self.value_at(p[1]) - a) / (b - a)
            }
        };
        let ease = if arriving {
            Ease::Bezier(x1, y1, x, y(y2))
        } else {
            Ease::Bezier(x, y(y1), x2, y2)
        };
        self.ease_key(key, ease);
        self.touched();
    }

    pub fn pointer_up(&mut self) {
        if self.drag.take().is_some() {
            self.redraw = true;
        }
    }

    fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.start = (self.start + dx as f64 / self.scale).max(-40.0 / self.scale);
        match self.view {
            View::Sheet => {
                let all = self.rows().len() as f32 * ROW;
                let most = (all - (self.viewport[1] - RULER)).max(0.0);
                self.scroll = (self.scroll + dy).clamp(0.0, most);
            }
            View::Graph => self.level -= dy as f64 / self.rise,
        }
        self.redraw = true;
    }

    /// The wheel over `(x, y)`: scrolls, or with ⌘ zooms time (with Shift
    /// too, value).
    pub fn wheel(&mut self, dx: f32, dy: f32, x: f32, y: f32, mods: Mods) {
        if !mods.command() {
            self.scroll_by(dx, dy);
        } else if mods.shift && self.view == View::Graph {
            let v = self.value_at(y);
            self.rise = (self.rise * (-dy as f64 * 0.01).exp()).clamp(1e-9, 1e9);
            self.level += v - self.value_at(y);
            self.redraw = true;
        } else {
            self.pinch((-dy * 0.01).exp(), x);
        }
    }

    /// Zooms time by `scale` about `x`.
    pub fn pinch(&mut self, scale: f32, x: f32) {
        let t = self.time_at(x);
        self.scale = (self.scale * scale as f64).clamp(1e-3, 1e5);
        self.start += t - self.time_at(x);
        self.redraw = true;
    }

    /// The nearest key before or after the playhead.
    fn neighbour(&self, forward: bool) -> Option<f64> {
        let rows = self.rows();
        let times = rows
            .iter()
            .filter_map(|n| self.keys(n))
            .flat_map(Keys::keys)
            .map(|k| k.time);
        if forward {
            times
                .filter(|&t| t > self.time + 1e-9)
                .min_by(f64::total_cmp)
        } else {
            times
                .filter(|&t| t < self.time - 1e-9)
                .max_by(f64::total_cmp)
        }
    }

    /// A key by its DOM name (`"a"`, `"Backspace"`, `" "`).
    pub fn key(&mut self, key: &str, mods: Mods) {
        self.redraw = true;
        let frame = if self.fps > 0.0 { 1.0 / self.fps } else { 0.1 };
        let k = key.to_lowercase();
        match (k.as_str(), mods.command(), mods.shift) {
            ("z", true, false) => self.undo(),
            ("z", true, true) | ("y", true, _) => self.redo(),
            ("c", true, _) => {
                self.copy();
            }
            ("x", true, _) => {
                self.copy();
                self.delete_selected();
            }
            ("v", true, _) => self.paste(),
            ("a", true, _) => self.select_all(),
            (_, true, _) => {}
            ("backspace" | "delete", ..) => self.delete_selected(),
            (" ", ..) => self.playing = !self.playing,
            ("arrowleft", ..) => self.seek(self.on_frame(self.time - frame)),
            ("arrowright", ..) => self.seek(self.on_frame(self.time + frame)),
            ("home", ..) => self.seek(0.0),
            ("end", ..) => self.seek(self.end()),
            ("," | "<", ..) => {
                if let Some(t) = self.neighbour(false) {
                    self.seek(t);
                }
            }
            ("." | ">", ..) => {
                if let Some(t) = self.neighbour(true) {
                    self.seek(t);
                }
            }
            ("k", ..) => {
                let on: Vec<String> = self
                    .rows()
                    .into_iter()
                    .filter(|n| self.tracks.contains(n))
                    .collect();
                let mut made = BTreeSet::new();
                let steps = self.undo.len();
                for n in on {
                    made.extend(self.add_key(&n, self.time));
                }
                // One press, one step back.
                self.undo
                    .truncate(if made.is_empty() { steps } else { steps + 1 });
                if !made.is_empty() {
                    self.selection = made;
                }
            }
            ("f", ..) => self.fit(),
            ("g", ..) => {
                self.view = match self.view {
                    View::Sheet => View::Graph,
                    View::Graph => View::Sheet,
                };
                self.fit();
            }
            ("h", ..) => self.set_ease(Ease::Hold),
            ("l", ..) => self.set_ease(Ease::Linear),
            ("s", ..) => self.set_ease(Ease::Smooth),
            ("b", ..) => self.set_ease(Ease::Bezier(0.0, 0.0, 1.0, 1.0)),
            ("escape", ..) => {
                self.selection.clear();
                self.tracks.clear();
            }
            _ => {}
        }
    }

    /// Times for the ruler's marks and figures: round ones, far enough apart
    /// to read.
    pub fn ticks(&self) -> Vec<(f64, String)> {
        let least = 70.0 / self.scale;
        let mut step = 10f64.powf(least.log10().floor());
        for k in [2.0, 2.5, 2.0] {
            if step < least {
                step *= k;
            }
        }
        let digits = (-step.log10().floor()).max(0.0) as usize;
        // 0.25 needs one more figure than its size says.
        let digits = digits + ((step * 10f64.powi(digits as i32)).fract() > 1e-6) as usize;
        let from = (self.start.max(0.0) / step).ceil() as i64;
        let to = (self.time_at(self.viewport[0]) / step).floor() as i64;
        (from..=to.min(from + 1000))
            .map(|i| {
                let t = i as f64 * step;
                (t, format!("{t:.digits$}s"))
            })
            .collect()
    }
}
