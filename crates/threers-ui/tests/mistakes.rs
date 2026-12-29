//! A release build's way with mistakes (see `threers_ui::mistake`): bad
//! CSS and a gone node's id are reported and skipped, not a crash. (Its
//! own test binary: the setting is the process's.)

use std::sync::{Arc, Mutex};

use threers_ui::tailwind::Tailwind;
use threers_ui::{css, mistake, tw, Length, Style, Ui};

#[test]
fn mistakes_are_reported_and_skipped() {
    mistake::set_panics(Some(false));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    mistake::set_hook(move |m| s2.lock().unwrap().push(m.to_owned()));

    // CSS it doesn't take: the rest of the style still applies
    let mut s = Style::default();
    css::apply(&mut s, "float", "left");
    css::apply(&mut s, "opacity", "0.5");
    assert_eq!(s.opacity, 0.5);

    // a node removed, then used: read as an empty box, changes dropped
    let mut ui = Ui::new();
    let root = ui.root();
    let gone = ui.add_box(root, Style::default());
    ui.remove(gone);
    // (its slot taken by another)
    let kept = ui.add_box(root, Style::default());
    let _ = ui.rect(gone);
    ui.style_mut(gone).opacity = 0.5;
    ui.set_style(gone, Style::default());
    assert!(ui.contains(kept));
    assert_eq!(ui.style(kept).opacity, 1.0, "the new node untouched");

    // a class it can't read: the others still apply
    let b = ui.add_tw(root, "opacity-50 uppercase h-10");
    assert_eq!(ui.style(b).opacity, 0.5);
    assert_eq!(ui.style(b).height, Length::Px(40.0));
    ui.set_tw(b, "peer-hover:h-2 h-8 [float:left]");
    assert_eq!(ui.style(b).height, Length::Px(32.0));
    assert_eq!(tw("h-10 hover:h-8 nonsense").height, Length::Px(40.0));
    // inside a component: only that class is left out of it
    ui.set_global(Tailwind::default().component("mine", "h-10 uppercase opacity-50"));
    let c = ui.add_tw(root, "mine");
    assert_eq!(ui.style(c).height, Length::Px(40.0));
    assert_eq!(ui.style(c).opacity, 0.5);

    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(|m| m.contains("unsupported `float")),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|m| m.contains("is not in this Ui")),
        "{seen:?}"
    );
    for class in ["`uppercase`", "`nonsense`", "`mine (uppercase)`"] {
        assert!(seen.iter().any(|m| m.contains(class)), "{class}: {seen:?}");
    }
    // each once
    let stale = seen
        .iter()
        .filter(|m| m.contains("is not in this Ui"))
        .count();
    assert!(stale <= 3, "{seen:?}");
}
