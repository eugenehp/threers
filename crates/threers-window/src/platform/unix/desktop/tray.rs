//! Items at the end of the desktop's bar (`StatusNotifierItem`), and menus it
//! shows for a program (`com.canonical.dbusmenu`): the items' and the dock's.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::bus::{bytes, dict, properties, strings, variant, Bus, Message, Target, V};
use super::ui::{self, Does, Line, LineKind};
use super::{app, does, draw, lock, run, tell};
use crate::desktop::{Area, Control, DesktopEvent, Icon, IconFrom, MenuItem, StatusItem, Value};

/// The dock's menu.
pub(super) const QUICK: &str = "/dev/threers/DockMenu";
const MENU: &str = "com.canonical.dbusmenu";
const ITEM: &str = "org.kde.StatusNotifierItem";

struct Node {
    looks: Vec<(&'static str, V)>,
    children: Vec<usize>,
    does: Does,
}

#[derive(Default)]
struct Tree {
    /// The first is the menu itself.
    nodes: Vec<Node>,
    revision: u32,
}

impl Tree {
    fn add(&mut self, l: &Line) -> Option<usize> {
        // An underscore before a letter underlines it.
        let label = |t: &str| V::from(t.replace('_', "__"));
        let mut looks = Vec::new();
        let mut children: Vec<Line> = Vec::new();
        let mut does = Does::Nothing;
        let mut title = l.title.clone();
        let mut enabled = l.enabled;
        let mut check = l.checked.then_some(true);
        match &l.kind {
            LineKind::Separator => looks.push(("type", "separator".into())),
            LineKind::Header => enabled = false,
            LineKind::Does(d) => does = d.clone(),
            LineKind::Menu(sub) => children.clone_from(sub),
            LineKind::Control(c) => match c {
                Control::Toggle { id, title: t, on } => {
                    title.clone_from(t);
                    check = Some(*on);
                    does = Does::Control(id.clone(), Value::On(!on));
                }
                Control::Button { id, title: t, .. } | Control::Row { id, title: t, .. } => {
                    title.clone_from(t);
                    does = Does::Command(id.clone());
                }
                Control::Choice {
                    id,
                    choices,
                    chosen,
                }
                | Control::Segments {
                    id,
                    choices,
                    chosen,
                } => {
                    title = choices.get(*chosen).cloned().unwrap_or_default();
                    children = ui::choices(id, choices, *chosen);
                }
                Control::Label(t) | Control::Heading(t) => {
                    title.clone_from(t);
                    enabled = false;
                }
                // The desktop's menus have no sliders and fields.
                _ => return None,
            },
        }
        if l.kind != LineKind::Separator {
            let title = match (&*l.subtitle, &*l.badge) {
                ("", "") => title,
                ("", b) | (b, _) => format!("{title}  ({b})"),
            };
            looks.push(("label", label(&title)));
            looks.push(("enabled", enabled.into()));
        }
        if let Some(on) = check {
            looks.push(("toggle-type", "checkmark".into()));
            looks.push(("toggle-state", V::I32(on.into())));
        }
        if let Some(i) = &l.icon {
            match &i.from {
                IconFrom::Symbol(n) => looks.push(("icon-name", draw::theme_name(n).into())),
                _ => {
                    if let Some(p) = draw::picture(i, 32).and_then(|p| p.fit(32)) {
                        looks.push(("icon-data", bytes(&p.png())));
                    }
                }
            }
        }
        if !children.is_empty() {
            looks.push(("children-display", "submenu".into()));
        }
        self.nodes.push(Node {
            looks,
            children: Vec::new(),
            does,
        });
        let i = self.nodes.len() - 1;
        let children = children.iter().filter_map(|c| self.add(c)).collect();
        self.nodes[i].children = children;
        Some(i)
    }

    /// `(ia{sv}av)`.
    fn layout(&self, i: usize, depth: i64) -> V {
        let n = &self.nodes[i];
        let children = if depth == 0 { &[][..] } else { &n.children };
        let below = children.iter().map(|c| variant(self.layout(*c, depth - 1)));
        V::Struct(vec![
            V::I32(i as i32),
            dict(n.looks.iter().cloned()),
            V::Array("v".into(), below.collect()),
        ])
    }
}

static MENUS: Mutex<Option<HashMap<String, Tree>>> = Mutex::new(None);

/// Puts a menu at a path, in place of the one there.
pub(super) fn set_menu(path: &str, items: &[MenuItem]) {
    let Some(bus) = Bus::session() else { return };
    let mut tree = Tree::default();
    tree.nodes.push(Node {
        looks: vec![("children-display", "submenu".into())],
        children: Vec::new(),
        does: Does::Nothing,
    });
    let all = ui::lines(items)
        .iter()
        .filter_map(|l| tree.add(l))
        .collect();
    tree.nodes[0].children = all;
    let (revision, new) = {
        let mut menus = lock(&MENUS);
        let menus = menus.get_or_insert_default();
        let before = menus.get(path).map(|t| t.revision);
        tree.revision = before.unwrap_or(0) + 1;
        let r = tree.revision;
        menus.insert(path.into(), tree);
        (r, before.is_none())
    };
    if new {
        let at = path.to_owned();
        bus.serve(path, move |m| menu(&at, m));
    } else {
        let what = vec![V::U32(revision), V::I32(0)];
        bus.tell(path, MENU, "LayoutUpdated", what);
    }
}

fn menu(path: &str, m: &Message) -> Option<Vec<V>> {
    let all = || {
        vec![
            ("Version", V::U32(3)),
            ("TextDirection", "ltr".into()),
            ("Status", "normal".into()),
            ("IconThemePath", strings(Vec::<String>::new())),
        ]
    };
    if let Some(v) = properties(m, MENU, all) {
        return Some(v);
    }
    let menus = lock(&MENUS);
    let t = menus.as_ref()?.get(path)?;
    let node = |v: &V| t.nodes.get(usize::try_from(v.int()?).ok()?);
    let event = |id: &V, kind: &V| {
        if kind.str() == Some("clicked")
            && let Some(n) = node(id)
        {
            let d = n.does.clone();
            run(move || does(d));
        }
    };
    match &*m.member {
        "GetLayout" => {
            let i = usize::try_from(m.body.first()?.int()?).ok()?;
            t.nodes.get(i)?;
            let depth = m.body.get(1)?.int()?;
            Some(vec![V::U32(t.revision), t.layout(i, depth)])
        }
        "GetGroupProperties" => {
            let ids = m.body.first()?.list();
            let all: Vec<V> = if ids.is_empty() {
                (0..t.nodes.len() as i32).map(V::I32).collect()
            } else {
                ids.to_vec()
            };
            let one = |id: &V| {
                Some(V::Struct(vec![
                    id.clone(),
                    dict(node(id)?.looks.iter().cloned()),
                ]))
            };
            let all = all.iter().filter_map(one).collect();
            Some(vec![V::Array("(ia{sv})".into(), all)])
        }
        "GetProperty" => {
            let name = m.body.get(1)?.str()?;
            let v = node(m.body.first()?)?.looks.iter().find(|l| l.0 == name)?;
            Some(vec![variant(v.1.clone())])
        }
        "Event" => {
            event(m.body.first()?, m.body.get(1)?);
            Some(vec![])
        }
        "EventGroup" => {
            for e in m.body.first()?.list() {
                if let [id, kind, ..] = e.list() {
                    event(id, kind);
                }
            }
            Some(vec![V::Array("i".into(), vec![])])
        }
        "AboutToShow" => Some(vec![false.into()]),
        "AboutToShowGroup" => {
            let none = || V::Array("i".into(), vec![]);
            Some(vec![none(), none()])
        }
        _ => None,
    }
}

/// An item, as it is now.
struct Shown {
    path: String,
    is: StatusItem,
    /// Its pictures, big-endian `a(iiay)`, and the one of them that is up.
    icon: V,
    named: String,
    /// Changes with each picture that is put up, to end what moves the last.
    turn: u64,
}
static ITEMS: Mutex<Option<HashMap<String, Shown>>> = Mutex::new(None);

fn pixmaps(p: &draw::Pixels) -> V {
    let one = |size: u32| {
        let p = p.fit(size)?;
        let argb: Vec<u8> = p
            .rgba
            .chunks_exact(4)
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect();
        let size = V::I32(size as i32);
        Some(V::Struct(vec![size.clone(), size, bytes(&argb)]))
    };
    V::Array(
        "(iiay)".into(),
        [22, 44].into_iter().filter_map(one).collect(),
    )
}

pub(super) fn set(name: &str, item: Option<StatusItem>) {
    let Some(bus) = Bus::session() else {
        return log::warn!("no status items: there is no D-Bus");
    };
    let mut items = lock(&ITEMS);
    let items = items.get_or_insert_default();
    let Some(is) = item else {
        if let Some(old) = items.remove(name) {
            bus.unserve(&old.path);
            bus.unserve(&format!("{}/Menu", old.path));
            // The watcher drops what its name has left; with others still on
            // the same name, it is told to look away.
            bus.tell(&old.path, ITEM, "NewStatus", vec!["Passive".into()]);
        }
        return;
    };
    static TURN: AtomicU64 = AtomicU64::new(1);
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let (new, path) = match items.get(name) {
        Some(s) => (false, s.path.clone()),
        None => (true, format!("/dev/threers/Status/n{turn}")),
    };
    let frames = is.icon.as_ref().and_then(|i| draw::frames(i, 44));
    // By its name, the bar draws it in its own colours.
    let named = match is.icon.as_ref().map(|i| &i.from) {
        Some(IconFrom::Symbol(n)) => draw::bar_name(n),
        Some(IconFrom::Named(n)) => draw::theme_name(n),
        _ => String::new(),
    };
    let first = frames.as_ref().and_then(|f| f.first());
    let icon = match first {
        Some(f) if named.is_empty() => pixmaps(&f.0),
        _ => V::Array("(iiay)".into(), vec![]),
    };
    let menu = format!("{path}/Menu");
    set_menu(&menu, &is.items);
    let times = is.icon.as_ref().and_then(|i: &Icon| i.times);
    items.insert(
        name.into(),
        Shown {
            path: path.clone(),
            is,
            icon,
            named,
            turn,
        },
    );
    let (bus2, name) = (bus.clone(), name.to_owned());
    if new {
        let at = name.clone();
        bus.serve(&path, move |m| answer(&at, m));
        let to = Target {
            name: "org.kde.StatusNotifierWatcher",
            path: "/StatusNotifierWatcher",
            interface: "org.kde.StatusNotifierWatcher",
        };
        let me = vec![path.as_str().into()];
        bus.call(to, "RegisterStatusNotifierItem", me, |r| {
            if let Err(e) = r {
                log::warn!("this desktop shows no status items: {e}");
            }
        });
    } else {
        for what in ["NewIcon", "NewTitle", "NewToolTip"] {
            bus.tell(&path, ITEM, what, vec![]);
        }
    }
    // One that moves is given anew for each picture.
    if let Some(all) = frames.filter(|f| f.len() > 1) {
        std::thread::spawn(move || {
            let all: Vec<_> = all.iter().map(|f| (pixmaps(&f.0), f.1)).collect();
            let mut round = 0;
            while times.is_none_or(|n| round < n) {
                for (icon, stay) in &all {
                    let still = match lock(&ITEMS).as_mut().and_then(|i| i.get_mut(&name)) {
                        Some(s) if s.turn == turn => {
                            s.icon = icon.clone();
                            true
                        }
                        _ => false,
                    };
                    if !still {
                        return;
                    }
                    bus2.tell(&path, ITEM, "NewIcon", vec![]);
                    // The bar is another program: not at any rate.
                    std::thread::sleep((*stay).max(Duration::from_millis(50)));
                }
                round += 1;
            }
        });
    }
}

fn answer(name: &str, m: &Message) -> Option<Vec<V>> {
    let items = lock(&ITEMS);
    let s = items.as_ref()?.get(name)?;
    let pressed = s.is.press || s.is.popover.is_some();
    let none = || V::Array("(iiay)".into(), vec![]);
    let all = || {
        let title = if s.is.title.is_empty() {
            app::name()
        } else {
            s.is.title.clone()
        };
        let tip = vec!["".into(), none(), s.is.tool_tip.as_str().into(), "".into()];
        vec![
            ("Category", "ApplicationStatus".into()),
            ("Id", format!("{}{name}", app::id()).into()),
            ("Title", title.into()),
            ("Status", "Active".into()),
            ("WindowId", V::I32(0)),
            ("IconName", s.named.as_str().into()),
            ("IconPixmap", s.icon.clone()),
            ("IconThemePath", "".into()),
            ("OverlayIconName", "".into()),
            ("OverlayIconPixmap", none()),
            ("AttentionIconName", "".into()),
            ("AttentionIconPixmap", none()),
            ("AttentionMovieName", "".into()),
            ("ToolTip", V::Struct(tip)),
            ("ItemIsMenu", (!pressed).into()),
            ("Menu", V::Path(format!("{}/Menu", s.path))),
            // Ubuntu's: words beside the picture.
            ("XAyatanaLabel", s.is.title.as_str().into()),
            ("XAyatanaLabelGuide", s.is.title.as_str().into()),
        ]
    };
    if let Some(v) = properties(m, ITEM, all) {
        return Some(v);
    }
    match &*m.member {
        "Activate" | "SecondaryActivate" => {
            let at = |i: usize| m.body.get(i).and_then(V::float).unwrap_or(0.0);
            let at = Area::new(at(0), at(1), 1.0, 1.0);
            if let Some(w) = s.is.popover {
                run(move || super::super::bubble(w, at));
            } else if s.is.press {
                tell(DesktopEvent::StatusPressed {
                    id: name.into(),
                    at,
                });
            }
            Some(vec![])
        }
        "ContextMenu" | "Scroll" | "ProvideXdgActivationToken" => Some(vec![]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Menu;

    /// As a desktop's bar asks, over a bus.
    #[test]
    fn a_menu_is_told_and_pressed() {
        let Some(bus) = Bus::session() else {
            eprintln!("skipped: no session bus");
            return;
        };
        let path = "/dev/threers/TestMenu";
        set_menu(
            path,
            &[
                MenuItem::new("next", "Next_Part").checked(true),
                MenuItem::Submenu(Menu::new("More").item(MenuItem::new("x", "X"))),
                MenuItem::Control(Control::toggle("spin", "Spin", false)),
                MenuItem::Control(Control::slider("s", "S", 0.0, 0.0..=1.0)),
            ],
        );
        let me = bus.name.get().unwrap().clone();
        let to = Target {
            name: &me,
            path,
            interface: MENU,
        };
        let wait = Duration::from_secs(5);
        let body = vec![V::I32(0), V::I32(-1), strings(Vec::<String>::new())];
        let got = bus.ask(to, "GetLayout", body, wait).unwrap();
        let top = got[1].list()[2].list();
        assert_eq!(top.len(), 3);
        let looks = &top[0].list()[1];
        assert_eq!(looks.get("label").and_then(V::str), Some("Next__Part"));
        assert_eq!(looks.get("toggle-state").and_then(V::int), Some(1));
        assert_eq!(top[1].list()[2].list().len(), 1);
        assert!(menu(path, &Message::default()).is_none());
    }
}
