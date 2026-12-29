//! Every control of every page, pressed, typed into and left again, and what
//! each one opens pressed too. What a control opens or runs is only built
//! when it is used, so a mistake in it (a class that cannot be read, a clock
//! the platform lacks) shows only then, and takes the whole app down.
//!
//! The same test runs in a browser, where std's clocks and threads panic:
//!
//!   PACKAGE=threers-ui-demo TEST=press_everything scripts/wasm-browser-test.sh

use std::collections::{HashMap, HashSet};

use threers_ui::input::PointerButton;
use threers_ui::{FixedWidthText, KeyModifiers, NodeId, Role};
use threers_ui_demo::app::App;
use threers_ui_demo::pages;

#[cfg(target_arch = "wasm32")]
wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

/// A control as someone would name it, and which of those alike: nodes are built anew as pages change.
type Key = (String, String, usize);

fn is_text(k: &Key) -> bool {
    ["TextBox", "TextArea", "SearchBox"].contains(&k.0.as_str())
}

struct Page {
    app: App,
    t: f64,
    page: usize,
    /// Text controls that took the focus when pressed: that presses land.
    typed_in: usize,
}

impl Page {
    fn open(page: usize) -> Self {
        let mut p = Page {
            app: App::new(),
            t: 0.0,
            page,
            typed_in: 0,
        };
        p.back();
        p
    }

    /// To the page from wherever a press led, with nothing open.
    fn back(&mut self) {
        self.app.key("Escape", KeyModifiers::default());
        self.app.state.page = self.page;
        for _ in 0..3 {
            self.frame();
        }
    }

    fn frame(&mut self) {
        self.t += 1.0 / 60.0;
        self.app
            .frame(self.t, 1200.0, 800.0, &mut FixedWidthText(7.0));
    }

    fn controls(&self) -> Vec<(Key, NodeId)> {
        let mut alike = HashMap::new();
        let mut out = vec![];
        for a in self.app.ui.accessibility_tree() {
            // what is only read, and the boxes around controls
            let still = matches!(
                a.role,
                Role::None
                    | Role::Generic
                    | Role::Group
                    | Role::StaticText
                    | Role::Heading(_)
                    | Role::RadioGroup
                    | Role::ListBox
                    | Role::Image
                    | Role::List
                    | Role::Dialog
                    | Role::AlertDialog
                    | Role::TabList
                    | Role::TabPanel
                    | Role::Toolbar
                    | Role::Menu
                    | Role::MenuBar
                    | Role::Status
                    | Role::Alert
                    | Role::Region
                    | Role::Separator
                    | Role::ProgressBar
                    | Role::Navigation
                    | Role::Table
                    | Role::Tree
                    | Role::Grid
                    | Role::TreeGrid
                    | Role::Tooltip
            );
            // the list of pages, on all of them
            if still || pages::PAGES.iter().any(|(name, _)| a.name == *name) {
                continue;
            }
            // (a few of those that read the same: rows of a long list are one
            // control many times over)
            let name = (format!("{:?}", a.role), a.name);
            let n = alike.entry(name.clone()).or_insert(0);
            *n += 1;
            if *n <= 3 {
                out.push(((name.0, name.1, *n), a.id));
            }
        }
        out
    }

    fn find(&self, key: &Key) -> Option<NodeId> {
        self.controls()
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|c| c.1)
    }

    /// Presses it twice (a double press is its own path in a text), types
    /// and uses the arrows. Whether it was there to press.
    fn press(&mut self, n: NodeId, text: bool) -> bool {
        self.app.ui.scroll_into_view(n);
        self.frame();
        if !self.app.ui.contains(n) || self.app.ui.rect(n).width == 0.0 {
            return false;
        }
        let r = self.app.ui.rect(n);
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let m = &mut FixedWidthText(7.0);
        for _ in 0..if text { 2 } else { 1 } {
            self.app.pointer_move(x, y, m);
            self.app
                .pointer_down(x, y, PointerButton::Primary, false, m);
            self.app.pointer_up(x, y, PointerButton::Primary);
        }
        self.frame();
        if text && self.app.wants_text() {
            self.typed_in += 1;
        }
        if text {
            for k in ["a", "1", "ArrowLeft", "Backspace"] {
                self.app.key(k, KeyModifiers::default());
            }
        }
        self.frame();
        true
    }
}

/// Lets the browser have its thread back for a moment: a page that holds it
/// for minutes is taken for dead by the driver. Nothing to do natively.
async fn breathe() {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::prelude::*;
        #[wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(js_name = setTimeout)]
            fn set_timeout(f: &js_sys::Function, ms: i32) -> JsValue;
        }
        let soon = js_sys::Promise::new(&mut |done, _| {
            set_timeout(&done, 0);
        });
        wasm_bindgen_futures::JsFuture::from(soon).await.unwrap();
    }
}

/// Runs a test that never waits: `breathe` is ready at once natively.
#[cfg(not(target_arch = "wasm32"))]
fn run(test: impl Future<Output = ()>) {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(std::pin::pin!(test).poll(&mut cx).is_ready());
}

/// What is on every page: the header, whose toggles stay as they are left
/// (one of them takes every press for itself, one takes over typing), so a
/// page's test leaves them alone.
fn header() -> HashSet<Key> {
    let on = |page| -> HashSet<Key> {
        let controls = Page::open(page).controls();
        controls.into_iter().map(|c| c.0).collect()
    };
    &on(pages::BASICS) & &on(pages::XR)
}

/// How many controls of the page, and of what they open, were pressed, and
/// how many of them then took typing.
async fn press_all(page: usize) -> (usize, usize) {
    let mut p = Page::open(page);
    let mut done = header();
    let mut pressed = 0;
    for (key, _) in p.controls() {
        if !done.insert(key.clone()) {
            continue;
        }
        breathe().await;
        p.back();
        let Some(n) = p.find(&key) else { continue };
        let before: HashSet<Key> = p.controls().into_iter().map(|c| c.0).collect();
        if !p.press(n, is_text(&key)) {
            continue;
        }
        pressed += 1;
        let opened: Vec<Key> = p.controls().into_iter().map(|c| c.0).collect();
        for inner in opened {
            if before.contains(&inner) || !done.insert(inner.clone()) {
                continue;
            }
            breathe().await;
            // the press before may have closed it
            if p.find(&inner).is_none() {
                p.back();
                if let Some(n) = p.find(&key) {
                    p.press(n, false);
                }
            }
            if let Some(n) = p.find(&inner)
                && p.press(n, is_text(&inner))
            {
                pressed += 1;
            }
        }
    }
    (pressed, p.typed_in)
}

/// One test a page, so a failure names it: the page, the
/// controls pressed and the text controls that took typing, a little under
/// what they were when this was written.
macro_rules! pages {
    ($($name:ident: $page:expr, $least:expr, $texts:expr;)+) => {
        $(
            #[cfg(not(target_arch = "wasm32"))]
            #[test]
            fn $name() {
                run(on_page::$name());
            }
        )+

        #[cfg(not(target_arch = "wasm32"))]
        #[test]
        fn the_header() {
            run(on_page::the_header());
        }

        /// The tests themselves; a browser runs these as they are.
        mod on_page {
            use super::*;

            $(
                #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
                pub async fn $name() {
                    let (n, texts) = press_all($page).await;
                    #[cfg(not(target_arch = "wasm32"))]
                    println!("{}: {n} {texts}", stringify!($name));
                    #[cfg(target_arch = "wasm32")]
                    wasm_bindgen_test::console_log!("{}: {n} {texts}", stringify!($name));
                    let least: (usize, usize) = ($least, $texts);
                    assert!(n >= least.0, "pressed only {n}");
                    assert!(texts >= least.1, "only {texts} took typing");
                }
            )+

            /// Each control of the header and of its menu, on an app of its own.
            #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
            pub async fn the_header() {
                let fresh = |path: &[&Key]| {
                    let mut p = Page::open(pages::BASICS);
                    for key in path {
                        let n = p.find(key).unwrap_or_else(|| panic!("no {key:?}"));
                        p.press(n, is_text(key));
                    }
                    p
                };
                let (mut pressed, start) = (0, fresh(&[]).controls());
                for key in header() {
                    breathe().await;
                    let opened = fresh(&[&key]).controls();
                    pressed += 1;
                    for (inner, _) in opened {
                        if !start.iter().any(|(k, _)| *k == inner) {
                            breathe().await;
                            // (and the page used again, as it was left)
                            let mut p = fresh(&[&key, &inner]);
                            p.back();
                            pressed += 1;
                        }
                    }
                }
                assert!(pressed >= 10, "pressed only {pressed}");
            }
        }

        /// A page added to the demo is added here.
        #[test]
        #[cfg(not(target_arch = "wasm32"))]
        fn no_page_is_left_out() {
            let mut tested = [$($page),+];
            tested.sort_unstable();
            assert!(tested.into_iter().eq(0..pages::PAGES.len()));
        }
    };
}

pages! {
    basics: pages::BASICS, 13, 0;
    lists: pages::LISTS, 88, 0;
    text: pages::TEXT, 25, 1;
    layout: pages::LAYOUT, 202, 0;
    components: pages::COMPONENTS, 26, 1;
    screens: pages::SCREENS, 4, 0;
    depth: pages::DEPTH, 65, 0;
    shaders: pages::SHADERS, 15, 0;
    progress: pages::PROGRESS, 3, 0;
    toolkit: pages::TOOLKIT, 32, 1;
    tailwind: pages::TAILWIND, 11, 0;
    shadcn: pages::SHADCN, 243, 11;
    tables: pages::TABLES, 188, 0;
    chrome: pages::CHROME, 39, 1;
    pickers: pages::PICKERS, 51, 0;
    markup: pages::MARKUP, 24, 1;
    media: pages::MEDIA, 7, 0;
    accessibility: pages::ACCESSIBILITY, 8, 0;
    xr: pages::XR, 0, 0;
}
