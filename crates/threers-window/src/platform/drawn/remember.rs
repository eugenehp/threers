//! Where windows with a name for it were, and how large, for the next time.
//! Wayland does not say where a window is: there it is the size alone.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use super::app;
use crate::dpi::{LogicalSize, PhysicalPosition};
use crate::state::{Now, State};
use crate::WindowAttributes;

/// Logical width and height, the place, and whether it fills the display.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Was {
    size: (u32, u32),
    place: Option<(i32, i32)>,
    maximized: bool,
}

thread_local! {
    static OPEN: RefCell<Vec<(String, Weak<State>, Option<Was>)>> = const { RefCell::new(Vec::new()) };
}

fn read(all: &str, name: &str) -> Option<Was> {
    let line = all
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('\t'))?;
    let mut n = line.split(' ');
    let size = (n.next()?.parse().ok()?, n.next()?.parse().ok()?);
    let maximized = n.next()? == "1";
    let place = n.next().zip(n.next());
    let place = place.and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    Some(Was {
        size,
        place,
        maximized,
    })
}

fn written(all: &str, name: &str, w: &Was) -> String {
    let others = all.lines().filter(|l| l.split('\t').next() != Some(name));
    let mut out: String = others.flat_map(|l| [l, "\n"]).collect();
    let (x, y) = w.size;
    out += &format!("{name}\t{x} {y} {}", u8::from(w.maximized));
    if let Some((x, y)) = w.place {
        out += &format!(" {x} {y}");
    }
    out + "\n"
}

fn file() -> std::path::PathBuf {
    app::own().join("windows")
}

/// Has a new window be as the last of its name was.
pub(in super::super) fn apply(a: &mut WindowAttributes) -> Option<String> {
    let name = a.looks.remember.clone()?.replace(['\t', '\n'], " ");
    let all = std::fs::read_to_string(file()).unwrap_or_default();
    if let Some(w) = read(&all, &name) {
        a.inner_size = Some(LogicalSize::new(w.size.0, w.size.1).into());
        a.maximized |= w.maximized;
        if let (None, Some((x, y))) = (a.position, w.place) {
            a.position = Some(PhysicalPosition::new(x, y).into());
        }
    }
    Some(name)
}

pub(in super::super) fn watch(name: String, state: &Arc<State>) {
    OPEN.with_borrow_mut(|o| o.push((name, Arc::downgrade(state), None)));
}

fn now(n: &Now, before: Option<Was>) -> Option<Was> {
    if n.fullscreen || n.size.width == 0 {
        return before;
    }
    // One that fills the display goes back to what it was before.
    if let (true, Some(b)) = (n.maximized, before) {
        return Some(Was {
            maximized: true,
            ..b
        });
    }
    let s: LogicalSize<u32> = n.size.to_logical(n.scale);
    Some(Was {
        size: (s.width, s.height),
        place: n.position.map(|p| (p.x, p.y)),
        maximized: n.maximized,
    })
}

/// Each time round the loop: those that are gone are written down.
pub(in super::super) fn look() {
    OPEN.with_borrow_mut(|o| {
        o.retain_mut(|(name, state, was)| {
            if let Some(s) = state.upgrade() {
                let n = *s.now();
                *was = now(&n, *was);
                return true;
            }
            keep(name, *was);
            false
        });
    });
}

/// The program ends, whatever is open.
pub(in super::super) fn done() {
    look();
    for (name, _, was) in OPEN.take() {
        keep(&name, was);
    }
}

fn keep(name: &str, was: Option<Was>) {
    let Some(was) = was else { return };
    let all = std::fs::read_to_string(file()).unwrap_or_default();
    if let Err(e) = app::write(&file(), written(&all, name, &was).as_bytes()) {
        log::warn!("where a window was: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read() {
        let a = Was {
            size: (800, 600),
            place: Some((-5, 40)),
            maximized: false,
        };
        let b = Was {
            size: (1, 2),
            place: None,
            maximized: true,
        };
        let all = written(&written("", "main", &a), "main 2", &b);
        assert_eq!(read(&all, "main"), Some(a));
        assert_eq!(read(&all, "main 2"), Some(b));
        let all = written(&all, "main", &b);
        assert_eq!((read(&all, "main"), all.lines().count()), (Some(b), 2));
        assert_eq!(read("main\tx y", "main"), None);
        assert_eq!(read(&all, "mai"), None);
    }
}
