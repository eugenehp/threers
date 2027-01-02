//! What a screen reader is told: AT-SPI, on a bus of its own. The windows,
//! the bars and panes drawn here, and what the program says is in its
//! pictures ([`crate::desktop::set_elements`]).

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::bus::{dict, properties, strings, Bus, Message, Target, V};
use super::{app, lock, run, tell};
use crate::desktop::{Area, DesktopEvent, Element, ElementAction, ElementRole};
use crate::WindowId;

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const BASE: &str = "/org/a11y/atspi/accessible/";
const NULL: &str = "/org/a11y/atspi/null";

/// A window, as it is told.
struct Told {
    id: WindowId,
    title: String,
    active: bool,
    size: (f64, f64),
    /// What the program says is in its contents, and what the whole is.
    label: String,
    inside: Vec<Element>,
    /// Each bar or pane: its number, and what is in it, placed in the window.
    bars: Vec<(usize, Vec<Element>)>,
    /// Where the contents begin.
    contents: (f64, f64),
}
static WINDOWS: Mutex<Vec<Told>> = Mutex::new(Vec::new());
static BUS: OnceLock<Option<Arc<Bus>>> = OnceLock::new();

/// Whether a screen reader runs.
pub(super) fn wanted() -> bool {
    let to = Target {
        name: "org.a11y.Bus",
        path: "/org/a11y/bus",
        interface: "org.freedesktop.DBus.Properties",
    };
    let what = vec!["org.a11y.Status".into(), "ScreenReaderEnabled".into()];
    let got = Bus::session().map(|b| b.ask(to, "Get", what, Duration::from_millis(500)));
    matches!(got, Some(Ok(v)) if v.first().and_then(V::bool) == Some(true))
}

/// Joins the others on their bus, on a thread of its own: it may have to be
/// started first.
fn join() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            BUS.get_or_init(|| {
                let to = Target {
                    name: "org.a11y.Bus",
                    path: "/org/a11y/bus",
                    interface: "org.a11y.Bus",
                };
                let wait = Duration::from_secs(5);
                let at = Bus::session()?.ask(to, "GetAddress", vec![], wait).ok()?;
                let bus = Bus::open(at.first()?.str()?)?;
                bus.serve(BASE, answer);
                // What a client may have for its own: nothing, it asks each.
                bus.serve("/org/a11y/atspi/cache", |m| {
                    let none = V::Array("((so)(so)(so)iiassusau)".into(), Vec::new());
                    (m.member == "GetItems").then(|| vec![none])
                });
                let registry = Target {
                    name: "org.a11y.atspi.Registry",
                    path: ROOT,
                    interface: "org.a11y.atspi.Socket",
                };
                let me = V::Struct(vec![name(&bus).into(), V::Path(ROOT.into())]);
                bus.call(registry, "Embed", vec![me], |r| {
                    if let Err(e) = r {
                        log::debug!("no screen readers: {e}");
                    }
                });
                Some(bus)
            });
        });
    });
}

fn name(bus: &Bus) -> &str {
    bus.name.get().map_or("", |n| n)
}

/// `siiva{sv}`, which every event is.
fn event(path: &str, class: &str, member: &str, detail: &str, n: i32, what: V) {
    if let Some(Some(bus)) = BUS.get() {
        let body = vec![
            detail.into(),
            V::I32(n),
            V::I32(0),
            V::Variant(Box::new(what)),
            dict([]),
        ];
        let class = format!("org.a11y.atspi.Event.{class}");
        bus.tell(path, &class, member, body);
    }
}

fn at_window(id: WindowId, change: impl FnOnce(&mut Told)) {
    let mut all = lock(&WINDOWS);
    let i = all.iter().position(|w| w.id == id).unwrap_or_else(|| {
        all.push(Told {
            id,
            title: String::new(),
            active: false,
            size: (0.0, 0.0),
            label: String::new(),
            inside: Vec::new(),
            bars: Vec::new(),
            contents: (0.0, 0.0),
        });
        all.len() - 1
    });
    change(&mut all[i]);
}

fn path_of(id: WindowId) -> String {
    format!("{BASE}w{}", u64::from(id))
}

/// What the program says is in a window's contents.
pub(super) fn set(id: WindowId, label: String, all: Vec<Element>) {
    join();
    at_window(id, |w| {
        w.label = label;
        w.inside = all;
    });
    let none = V::Str(String::new());
    event(
        &format!("{}/c", path_of(id)),
        "Object",
        "ChildrenChanged",
        "add",
        0,
        none,
    );
}

/// A window, as the backend has it: told when something has changed.
pub(in super::super) fn window(id: WindowId, title: &str, active: bool, size: (f64, f64)) {
    join();
    let mut was = (false, true);
    at_window(id, |w| {
        was = (w.active, w.title.is_empty());
        w.title = title.into();
        w.active = active;
        w.size = size;
    });
    if was.0 != active || was.1 {
        let member = if active { "Activate" } else { "Deactivate" };
        event(&path_of(id), "Window", member, "", 0, V::Str(title.into()));
    }
}

pub(in super::super) fn bars(id: WindowId, all: Vec<(usize, Vec<Element>)>, contents: (f64, f64)) {
    at_window(id, |w| {
        w.bars = all;
        w.contents = contents;
    });
}

pub(in super::super) fn gone(id: WindowId) {
    event(
        &path_of(id),
        "Window",
        "Destroy",
        "",
        0,
        V::Str(String::new()),
    );
    lock(&WINDOWS).retain(|w| w.id != id);
}

pub(super) fn announce(text: &str, now: bool) {
    join();
    let n = if now { 2 } else { 1 };
    event(ROOT, "Object", "Announcement", "", n, V::Str(text.into()));
}

/// What a path leads to.
enum At<'a> {
    Root(&'a [Told]),
    Window(&'a Told),
    Contents(&'a Told),
    Bar(&'a Told, usize),
    /// Of the program's, or of a bar.
    Element(&'a Told, Option<usize>, &'a Element),
}

fn find<'a>(all: &'a [Told], path: &str) -> Option<At<'a>> {
    if path == ROOT {
        return Some(At::Root(all));
    }
    let mut parts = path.strip_prefix(BASE)?.split('/');
    let n: u64 = parts.next()?.strip_prefix('w')?.parse().ok()?;
    let w = all.iter().find(|w| u64::from(w.id) == n)?;
    let Some(next) = parts.next() else {
        return Some(At::Window(w));
    };
    let (bar, mut among) = if next == "c" {
        (None, &w.inside)
    } else {
        let b: usize = next.strip_prefix('b')?.parse().ok()?;
        (Some(b), &w.bars.iter().find(|x| x.0 == b)?.1)
    };
    let mut here = None;
    for p in parts {
        let e = among.get(p.parse::<usize>().ok()?)?;
        here = Some(e);
        among = &e.children;
    }
    Some(match (here, bar) {
        (Some(e), _) => At::Element(w, bar, e),
        (None, None) => At::Contents(w),
        (None, Some(b)) => At::Bar(w, b),
    })
}

impl At<'_> {
    /// As the specification numbers them.
    fn role(&self) -> (u32, &'static str) {
        match self {
            At::Root(_) => (75, "application"),
            At::Window(_) => (23, "frame"),
            At::Contents(_) => (39, "panel"),
            At::Bar(..) => (63, "tool bar"),
            At::Element(.., e) => match e.role {
                ElementRole::Group => (39, "panel"),
                ElementRole::Button => (43, "push button"),
                ElementRole::Image => (27, "image"),
                ElementRole::Text => (29, "label"),
                ElementRole::Slider => (51, "slider"),
                ElementRole::CheckBox => (7, "check box"),
                ElementRole::Link => (88, "link"),
                ElementRole::Field => (79, "entry"),
            },
        }
    }
    fn label(&self) -> String {
        match self {
            At::Root(_) => app::name(),
            At::Window(w) => w.title.clone(),
            At::Contents(w) => w.label.clone(),
            At::Bar(..) => String::new(),
            At::Element(.., e) => match (e.role, &*e.value) {
                (ElementRole::CheckBox, _) | (_, "") => e.label.clone(),
                (_, v) => format!("{}, {v}", e.label),
            },
        }
    }
    fn children(&self, path: &str) -> Vec<String> {
        let below = |n: usize| (0..n).map(|i| format!("{path}/{i}")).collect();
        match self {
            At::Root(all) => all.iter().map(|w| path_of(w.id)).collect(),
            At::Window(w) => {
                let bars = w.bars.iter().map(|b| format!("{path}/b{}", b.0));
                bars.chain([format!("{path}/c")]).collect()
            }
            At::Contents(w) => below(w.inside.len()),
            At::Bar(w, b) => below(w.bars.iter().find(|x| x.0 == *b).map_or(0, |b| b.1.len())),
            At::Element(.., e) => below(e.children.len()),
        }
    }
    fn area(&self) -> Area {
        match self {
            At::Root(_) => Area::default(),
            At::Window(w) | At::Bar(w, _) => Area::new(0.0, 0.0, w.size.0, w.size.1),
            At::Contents(w) => {
                let (x, y) = w.contents;
                Area::new(x, y, w.size.0 - x, w.size.1 - y)
            }
            At::Element(w, bar, e) => {
                let mut a = e.area;
                if bar.is_none() {
                    a.x += w.contents.0;
                    a.y += w.contents.1;
                }
                a
            }
        }
    }
    /// Two words of bits.
    fn states(&self) -> V {
        // Enabled, sensitive, showing, visible.
        let mut all = 1u64 << 8 | 1 << 24 | 1 << 25 | 1 << 30;
        match self {
            At::Window(w) if w.active => all |= 1 << 1,
            At::Element(.., e) => {
                if e.role == ElementRole::CheckBox && !matches!(&*e.value, "" | "0" | "off") {
                    all |= 1 << 4;
                }
                if !matches!(e.role, ElementRole::Text | ElementRole::Group) {
                    all |= 1 << 11;
                }
            }
            _ => {}
        }
        V::Array(
            "u".into(),
            vec![V::U32(all as u32), V::U32((all >> 32) as u32)],
        )
    }
    fn actions(&self) -> &'static [(&'static str, ElementAction)] {
        match self {
            At::Element(.., e) => match e.role {
                ElementRole::Text | ElementRole::Group => &[],
                ElementRole::Slider => &[
                    ("increment", ElementAction::Increment),
                    ("decrement", ElementAction::Decrement),
                ],
                _ => &[("press", ElementAction::Press)],
            },
            _ => &[],
        }
    }
}

fn answer(m: &Message) -> Option<Vec<V>> {
    let bus = BUS.get()?.clone()?;
    let me = name(&bus).to_owned();
    let link = |p: &str| V::Struct(vec![me.as_str().into(), V::Path(p.into())]);
    let all = lock(&WINDOWS);
    let at = find(&all, &m.path)?;
    let parent = if m.path == ROOT {
        NULL.to_owned()
    } else {
        match m.path.rsplit_once('/') {
            Some((up, _)) if up.len() + 1 > BASE.len() => up.into(),
            _ => ROOT.into(),
        }
    };
    let accessible = || {
        let help = match &at {
            At::Element(.., e) => e.help.clone(),
            _ => String::new(),
        };
        vec![
            ("Name", at.label().into()),
            ("Description", help.into()),
            ("Parent", link(&parent)),
            ("ChildCount", V::I32(at.children(&m.path).len() as i32)),
            ("Locale", "".into()),
            ("AccessibleId", "".into()),
        ]
    };
    let application = || {
        vec![
            ("ToolkitName", "threers".into()),
            ("Version", env!("CARGO_PKG_VERSION").into()),
            ("AtspiVersion", "2.1".into()),
            ("Id", V::I32(0)),
        ]
    };
    let count = || vec![("NActions", V::I32(at.actions().len() as i32))];
    let held = properties(m, "org.a11y.atspi.Accessible", accessible)
        .or_else(|| properties(m, "org.a11y.atspi.Application", application))
        .or_else(|| properties(m, "org.a11y.atspi.Action", count));
    if held.is_some() {
        return held;
    }
    let a = at.area();
    let whole = |v: f64| V::I32(v.round() as i32);
    Some(match &*m.member {
        "GetChildAtIndex" => {
            let i = usize::try_from(m.body.first()?.int()?).ok()?;
            vec![link(at.children(&m.path).get(i).map_or(NULL, |p| p))]
        }
        "GetChildren" => {
            let all = at.children(&m.path).iter().map(|p| link(p)).collect();
            vec![V::Array("(so)".into(), all)]
        }
        "GetIndexInParent" => {
            let up = find(&all, &parent).map(|p| p.children(&parent));
            let i = up.and_then(|u| u.iter().position(|p| *p == m.path));
            vec![V::I32(i.map_or(-1, |i| i as i32))]
        }
        "GetRelationSet" => vec![V::Array("(ua(so))".into(), vec![])],
        "GetRole" => vec![V::U32(at.role().0)],
        "GetRoleName" | "GetLocalizedRoleName" => vec![at.role().1.into()],
        "GetState" => vec![at.states()],
        "GetAttributes" => vec![V::Array("{ss}".into(), vec![])],
        "GetApplication" => vec![link(ROOT)],
        "GetInterfaces" => {
            let mut all = vec!["org.a11y.atspi.Accessible"];
            all.push(match &at {
                At::Root(_) => "org.a11y.atspi.Application",
                _ => "org.a11y.atspi.Component",
            });
            if !at.actions().is_empty() {
                all.push("org.a11y.atspi.Action");
            }
            vec![strings(all)]
        }
        "GetExtents" => vec![V::Struct(vec![
            whole(a.x),
            whole(a.y),
            whole(a.width),
            whole(a.height),
        ])],
        "GetPosition" => vec![whole(a.x), whole(a.y)],
        "GetSize" => vec![whole(a.width), whole(a.height)],
        "GetLayer" => vec![V::U32(if matches!(at, At::Window(_)) { 7 } else { 3 })],
        "GetMDIZOrder" => vec![V::I16(0)],
        "GetAlpha" => vec![V::F64(1.0)],
        "Contains" => {
            let (x, y) = (m.body.first()?.float()?, m.body.get(1)?.float()?);
            let inside = x >= a.x && y >= a.y && x < a.x + a.width && y < a.y + a.height;
            vec![inside.into()]
        }
        "GetActions" => {
            let one = |(n, _): &(&str, _)| V::Struct(vec![(*n).into(), "".into(), "".into()]);
            vec![V::Array(
                "(sss)".into(),
                at.actions().iter().map(one).collect(),
            )]
        }
        "GetName" | "GetLocalizedName" => {
            let i = usize::try_from(m.body.first()?.int()?).ok()?;
            vec![at.actions().get(i)?.0.into()]
        }
        "GetKeyBinding" | "GetDescription" => vec!["".into()],
        "DoAction" | "GrabFocus" => {
            let At::Element(w, bar, e) = &at else {
                return Some(vec![false.into()]);
            };
            let action = if m.member == "GrabFocus" {
                ElementAction::Focus
            } else {
                let i = usize::try_from(m.body.first()?.int()?).ok()?;
                at.actions().get(i)?.1
            };
            let (w, id) = (w.id, e.id.clone());
            match *bar {
                Some(b) => run(move || super::super::press(w, b, &id)),
                None => tell(DesktopEvent::Element {
                    window_id: w,
                    id,
                    action,
                }),
            }
            vec![true.into()]
        }
        _ => return None,
    })
}
