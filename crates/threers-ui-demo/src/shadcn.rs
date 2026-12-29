//! The shadcn/ui page: every component of `threers_ui::shadcn`, each in a
//! preview as shadcn's own documentation shows it, in its variants and
//! states, working: the buttons press, the fields edit, the menus open,
//! all bound to the state below. The previews are on shadcn's background,
//! light or dark with the rest of the demo.

use threers_ui::binding::Binding;
use threers_ui::components::on_press;
use threers_ui::input::Input;
use threers_ui::shadcn::{
    self, BadgeVariant, Content, Icon, Size, ToggleSize, ToggleVariant, Variant,
};
use threers_ui::{NodeId, Role, Semantics, Ui};

use crate::app::State;

/// What the page's components are bound to.
#[derive(Debug)]
pub struct Gallery {
    /// Buttons pressed, and the last one's name.
    pub presses: u32,
    pub pressed: String,
    pub terms: bool,
    pub notify: bool,
    pub airplane: bool,
    pub wifi: bool,
    pub plan: usize,
    pub bold: bool,
    pub italic: bool,
    pub align: Vec<bool>,
    pub style: Vec<bool>,
    pub volume: f32,
    pub price: f32,
    pub email: String,
    pub password: String,
    pub bio: String,
    pub username: String,
    pub upload: f32,
    pub dialog: bool,
    pub alert: bool,
    pub sheet: bool,
    pub side: usize,
    pub drawer: bool,
    pub popover: bool,
    pub width: String,
    pub height: String,
    pub deleted: u32,
    pub fruit: Option<usize>,
    pub framework: Option<usize>,
    pub query: String,
    pub picked: String,
    pub tab: usize,
    pub faq: Vec<bool>,
    pub more: bool,
    pub page: usize,
    pub nav: usize,
    pub folded: bool,
    pub toasts: Vec<shadcn::Toast>,
    pub day: Option<threers_ui::view::Day>,
    pub date: Option<threers_ui::view::Day>,
    pub payments: shadcn::TableState,
    pub code: String,
    pub search: String,
    pub slide: usize,
}

impl Default for Gallery {
    fn default() -> Self {
        Gallery {
            presses: 0,
            pressed: String::new(),
            terms: true,
            notify: false,
            airplane: false,
            wifi: true,
            plan: 0,
            bold: false,
            italic: true,
            align: vec![false, true, false],
            style: vec![true, false, false],
            volume: 50.0,
            price: 250.0,
            email: String::new(),
            password: String::new(),
            bio: String::new(),
            username: String::new(),
            upload: 0.0,
            dialog: false,
            alert: false,
            sheet: false,
            side: 1,
            drawer: false,
            popover: false,
            width: "100%".into(),
            height: "25px".into(),
            deleted: 0,
            fruit: None,
            framework: None,
            query: String::new(),
            picked: String::new(),
            tab: 0,
            faq: vec![true, false, false],
            more: false,
            page: 1,
            nav: 0,
            folded: false,
            toasts: vec![],
            day: None,
            date: None,
            payments: Default::default(),
            code: String::new(),
            search: String::new(),
            slide: 0,
        }
    }
}

/// A binding to a field of the gallery's state.
#[macro_export]
macro_rules! sc {
    ($field:ident) => {
        threers_ui::binding::Binding::new(
            |s: &$crate::app::State| s.sc.$field.clone(),
            |s: &mut $crate::app::State, v| s.sc.$field = v,
        )
    };
}

/// What the page keeps up from the state.
pub struct ShadcnPage {
    status: NodeId,
    shown_presses: u32,
}

impl ShadcnPage {
    pub fn update(&mut self, ui: &mut Ui, s: &State) {
        if self.shown_presses != s.sc.presses {
            self.shown_presses = s.sc.presses;
            ui.set_text(self.status, format!("Pressed “{}”.", s.sc.pressed));
        }
    }
}

/// A component's section: its name, a line about it, and the preview to
/// fill, as shadcn's documentation lays them out.
pub(crate) fn section(ui: &mut Ui, page: NodeId, title: &str, about: &str) -> NodeId {
    let s = ui.add_tw(page, "flex flex-col gap-3 shrink-0");
    let h = ui.add_tw(s, "text-xl font-semibold text-foreground");
    ui.add_text(h, title);
    ui.set_semantics(h, Semantics::new(Role::Heading(3)));
    // (on the demo's page, not shadcn's background: in the demo's own
    // secondary colour, which keeps its contrast there)
    let a = ui.add_tw(s, "text-sm whitespace-normal");
    ui.token_style(
        a,
        &[("color", threers_ui::environment::Token::SecondaryText)],
    );
    ui.add_text(a, about);
    let preview = ui.add_tw(
        s,
        "flex flex-wrap items-center justify-center gap-4 min-h-[180px] rounded-lg border bg-background \
         p-10 text-foreground",
    );
    ui.set_semantics(
        preview,
        Semantics::new(Role::Group).label(format!("{title} preview")),
    );
    preview
}

/// A row in a preview.
pub(crate) fn row(ui: &mut Ui, parent: NodeId) -> NodeId {
    ui.add_tw(parent, "flex flex-wrap items-center justify-center gap-2")
}

/// A column in a preview.
pub(crate) fn column(ui: &mut Ui, parent: NodeId, classes: &str) -> NodeId {
    ui.add_tw(parent, &format!("flex flex-col gap-3 {classes}"))
}

fn pressed(input: &mut Input<State>, b: NodeId, name: &str) {
    let name = name.to_owned();
    on_press(input, b, move |s: &mut State| {
        s.sc.presses += 1;
        s.sc.pressed = name.clone();
    });
}

pub fn build(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) -> ShadcnPage {
    let _ = state;
    // (the Tailwind page sets shadcn's classes as the global already; the
    // components read them without it too)
    let status = ui.add_tw(page, "text-sm");
    ui.token_style(
        status,
        &[("color", threers_ui::environment::Token::SecondaryText)],
    );
    ui.add_text(status, "Press a button.");
    ui.set_semantics(status, Semantics::new(Role::Status));

    // Button
    let p = section(ui, page, "Button", "Displays a button or a component that looks like a button: six variants, four sizes, an icon, loading and disabled.");
    let r = row(ui, p);
    for v in Variant::ALL {
        let label = match v {
            Variant::Default => "Button",
            Variant::Destructive => "Destructive",
            Variant::Outline => "Outline",
            Variant::Secondary => "Secondary",
            Variant::Ghost => "Ghost",
            Variant::Link => "Link",
        };
        let b = shadcn::button(ui, r, label, v, Size::Default);
        pressed(input, b, label);
    }
    let r = row(ui, p);
    for (size, label) in [
        (Size::Sm, "Small"),
        (Size::Default, "Default"),
        (Size::Lg, "Large"),
    ] {
        let b = shadcn::button(ui, r, label, Variant::Outline, size);
        pressed(input, b, label);
    }
    let b = shadcn::button_with_icon(
        ui,
        r,
        Icon::ChevronRight,
        "Next",
        Variant::Outline,
        Size::Icon,
    );
    pressed(input, b, "Next");
    let b = shadcn::button_with_icon(ui, r, Icon::Plus, "New branch", Variant::Default, Size::Sm);
    pressed(input, b, "New branch");
    let b = shadcn::button(ui, r, "Please wait", Variant::Default, Size::Sm);
    let sp = shadcn::spinner(ui, b, "Loading", 16.0);
    ui.move_child(b, sp, 0);
    threers_ui::components::set_enabled(ui, b, false);

    // Button group
    let p = section(
        ui,
        page,
        "Button Group",
        "A container that groups related buttons together with consistent styling.",
    );
    let (_, bs) = shadcn::button_group(
        ui,
        p,
        "Archive",
        &["Archive", "Report", "Snooze"],
        Variant::Outline,
        Size::Default,
    );
    for (b, n) in bs.into_iter().zip(["Archive", "Report", "Snooze"]) {
        pressed(input, b, n);
    }
    let (_, bs) = shadcn::button_group(
        ui,
        p,
        "Pages",
        &["Previous", "Next"],
        Variant::Secondary,
        Size::Sm,
    );
    for (b, n) in bs.into_iter().zip(["Previous", "Next"]) {
        pressed(input, b, n);
    }

    // Badge
    let p = section(
        ui,
        page,
        "Badge",
        "Displays a badge or a component that looks like a badge.",
    );
    for (v, l) in
        BadgeVariant::ALL
            .into_iter()
            .zip(["Badge", "Secondary", "Destructive", "Outline"])
    {
        shadcn::badge(ui, p, l, v);
    }

    // Kbd
    let p = section(ui, page, "Kbd", "Displays a keyboard key or a shortcut.");
    let g = ui.add_tw(p, "flex items-center gap-1");
    for k in ["⌘", "⇧", "⌥", "⌃"] {
        shadcn::kbd(ui, g, k);
    }
    let g = ui.add_tw(p, "flex items-center gap-1 text-sm text-muted-foreground");
    shadcn::kbd(ui, g, "Ctrl");
    ui.add_text(g, "+");
    shadcn::kbd(ui, g, "B");

    // Spinner
    let p = section(
        ui,
        page,
        "Spinner",
        "An indicator that shows something is loading.",
    );
    for size in [16.0, 24.0, 32.0] {
        shadcn::spinner(ui, p, "Loading", size);
    }

    forms(ui, input, state, page);
    overlays(ui, input, state, page);
    menus(ui, input, state, page);
    navigation(ui, input, state, page);
    display(ui, input, page);
    data(ui, input, state, page);

    ShadcnPage {
        status,
        shown_presses: 0,
    }
}

fn forms(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    // Input
    let p = section(
        ui,
        page,
        "Input",
        "Displays a form input field: a line of text, a password, with a label and a button.",
    );
    let c = column(ui, p, "w-full max-w-sm");
    shadcn::input(ui, input, state, c, "Email", crate::sc!(email));
    shadcn::password(ui, input, state, c, "Password", crate::sc!(password));
    let r = ui.add_tw(c, "flex w-full items-center gap-2");
    shadcn::input(
        ui,
        input,
        state,
        r,
        "Subscribe with your email",
        crate::sc!(email),
    );
    let b = shadcn::button(ui, r, "Subscribe", Variant::Outline, Size::Default);
    pressed(input, b, "Subscribe");

    // Textarea
    let p = section(
        ui,
        page,
        "Textarea",
        "Displays a form textarea: lines of text that wrap.",
    );
    let c = column(ui, p, "w-full max-w-sm");
    shadcn::label(ui, c, "Your message");
    shadcn::textarea(
        ui,
        input,
        state,
        c,
        "Type your message here.",
        crate::sc!(bio),
        3,
    );
    let t = ui.add_tw(c, "text-sm text-muted-foreground");
    ui.add_text(t, "Your message will be copied to the support team.");

    // Field
    let p = section(ui, page, "Field", "A label, a control and a description together; the description turns into the error when the value is wrong (fewer than three characters here).");
    let c = column(ui, p, "w-full max-w-sm");
    let (f, under) = shadcn::field(
        ui,
        c,
        "Username",
        "Choose a unique username for your account.",
    );
    shadcn::input(ui, input, state, f, "shadcn", crate::sc!(username));
    let mut shown: Option<bool> = None;
    input.on_after_dispatch(move |_, ui, s: &mut State| {
        if !ui.contains(under) {
            return false;
        }
        let wrong = !s.sc.username.is_empty() && s.sc.username.chars().count() < 3;
        if shown != Some(wrong) {
            shown = Some(wrong);
            let about = "Choose a unique username for your account.";
            shadcn::field_error(
                ui,
                under,
                wrong.then_some("Must be at least 3 characters."),
                about,
            );
        }
        true
    });

    // Checkbox
    let p = section(
        ui,
        page,
        "Checkbox",
        "A control that allows the user to toggle between checked and not checked.",
    );
    let c = column(ui, p, "");
    shadcn::checkbox(
        ui,
        input,
        state,
        c,
        "Accept terms and conditions",
        crate::sc!(terms),
    );
    shadcn::checkbox(
        ui,
        input,
        state,
        c,
        "Send me notifications",
        crate::sc!(notify),
    );
    let d = shadcn::checkbox(ui, input, state, c, "Disabled", Binding::constant(false));
    threers_ui::components::set_enabled(ui, d, false);

    // Switch
    let p = section(
        ui,
        page,
        "Switch",
        "A control that allows the user to toggle between on and off.",
    );
    let c = column(ui, p, "");
    shadcn::switch(ui, input, state, c, "Airplane Mode", crate::sc!(airplane));
    shadcn::switch(ui, input, state, c, "Wi-Fi", crate::sc!(wifi));

    // Radio Group
    let p = section(ui, page, "Radio Group", "A set of checkable buttons, known as radio buttons, where no more than one can be checked at a time. The arrows move between them.");
    shadcn::radio_group(
        ui,
        input,
        state,
        p,
        "Spacing",
        &["Default", "Comfortable", "Compact"],
        crate::sc!(plan),
    );

    // Toggle
    let p = section(
        ui,
        page,
        "Toggle",
        "A two-state button that can be either on or off.",
    );
    shadcn::toggle(
        ui,
        input,
        state,
        p,
        "Toggle bold",
        Content::Text("B"),
        ToggleVariant::Default,
        ToggleSize::Default,
        crate::sc!(bold),
    );
    shadcn::toggle(
        ui,
        input,
        state,
        p,
        "Toggle italic",
        Content::Text("Italic"),
        ToggleVariant::Outline,
        ToggleSize::Sm,
        crate::sc!(italic),
    );

    // Toggle Group
    let p = section(
        ui,
        page,
        "Toggle Group",
        "A set of two-state buttons that can be toggled on or off: one at a time, or several.",
    );
    let items = [
        ("Align left", Content::Icon(Icon::ChevronLeft)),
        ("Align centre", Content::Icon(Icon::Minus)),
        ("Align right", Content::Icon(Icon::ChevronRight)),
    ];
    shadcn::toggle_group(
        ui,
        input,
        state,
        p,
        "Alignment",
        &items,
        ToggleVariant::Outline,
        ToggleSize::Default,
        false,
        crate::sc!(align),
    );
    let items = [
        ("Bold", Content::Text("B")),
        ("Italic", Content::Text("I")),
        ("Underline", Content::Text("U")),
    ];
    shadcn::toggle_group(
        ui,
        input,
        state,
        p,
        "Text style",
        &items,
        ToggleVariant::Default,
        ToggleSize::Default,
        true,
        crate::sc!(style),
    );

    // Slider
    let p = section(ui, page, "Slider", "An input where the user selects a value from within a given range: drag, press the track, or use the arrows, Page Up and Down, Home and End.");
    let c = column(ui, p, "w-3/5 gap-6");
    shadcn::slider(
        ui,
        input,
        state,
        c,
        "Volume",
        crate::sc!(volume),
        0.0..=100.0,
        1.0,
    );
    shadcn::slider(
        ui,
        input,
        state,
        c,
        "Price",
        crate::sc!(price),
        0.0..=1000.0,
        50.0,
    );

    // Progress
    let p = section(ui, page, "Progress", "Displays an indicator showing the completion progress of a task: here, the volume slider's.");
    let c = column(ui, p, "w-3/5");
    shadcn::progress(
        ui,
        input,
        state,
        c,
        "Upload",
        Binding::new(|s: &State| s.sc.volume / 100.0, |_, _| {}),
    );
}

fn overlays(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    let _ = state;
    // Dialog
    let p = section(ui, page, "Dialog", "A window overlaid on the page, rendering the content underneath inert. Escape, the ✕ or a click outside closes it; Tab stays inside.");
    let b = shadcn::button(ui, p, "Edit Profile", Variant::Outline, Size::Default);
    shadcn::opens(input, b, crate::sc!(dialog));
    shadcn::dialog(
        input,
        crate::sc!(dialog),
        "Edit profile",
        "Make changes to your profile here. Click save when you're done.",
        |ui, input, s, parts| {
            for (label, field) in [("Name", crate::sc!(username)), ("Email", crate::sc!(email))] {
                let r = ui.add_tw(parts.content, "flex flex-col gap-3");
                shadcn::label(ui, r, label);
                shadcn::input(ui, input, s, r, label, field);
            }
            let c = shadcn::button(ui, parts.footer, "Cancel", Variant::Outline, Size::Default);
            input.on_click(c, |s: &mut State, _, _| s.sc.dialog = false);
            let save = shadcn::button(
                ui,
                parts.footer,
                "Save changes",
                Variant::Default,
                Size::Default,
            );
            input.on_click(save, |s: &mut State, _, _| {
                s.sc.dialog = false;
                s.sc.presses += 1;
                s.sc.pressed = "Save changes".into();
            });
        },
    );

    // Alert Dialog
    let p = section(ui, page, "Alert Dialog", "A modal dialog that interrupts the user with important content and expects a response: only its buttons (or Escape) answer it.");
    let b = shadcn::button(ui, p, "Delete account", Variant::Destructive, Size::Default);
    shadcn::opens(input, b, crate::sc!(alert));
    shadcn::alert_dialog(input, crate::sc!(alert), "Are you absolutely sure?", "This action cannot be undone. This will permanently delete your account and remove your data from our servers.", "Cancel", "Continue", true, |s: &mut State| {
        s.sc.deleted += 1;
        s.sc.presses += 1;
        s.sc.pressed = "Continue (account deleted)".into();
    });

    // Sheet
    let p = section(ui, page, "Sheet", "Extends the Dialog to display content that complements the main content of the screen, from any edge.");
    let sides = [
        (shadcn::Side::Top, "top"),
        (shadcn::Side::Right, "right"),
        (shadcn::Side::Bottom, "bottom"),
        (shadcn::Side::Left, "left"),
    ];
    for (i, (_, name)) in sides.iter().enumerate() {
        let b = shadcn::button(ui, p, name, Variant::Outline, Size::Default);
        input.on_click(b, move |s: &mut State, _, _| {
            s.sc.side = i;
            s.sc.sheet = true;
        });
    }
    for (i, (side, _)) in sides.into_iter().enumerate() {
        let open = Binding::new(
            move |s: &State| s.sc.sheet && s.sc.side == i,
            |s: &mut State, v| s.sc.sheet = v,
        );
        shadcn::sheet(
            input,
            open,
            side,
            "Edit profile",
            "Make changes to your profile here. Click save when you're done.",
            |ui, input, s, parts| {
                for (label, field) in [("Name", crate::sc!(username)), ("Email", crate::sc!(email))]
                {
                    let r = ui.add_tw(parts.content, "flex flex-col gap-3");
                    shadcn::label(ui, r, label);
                    shadcn::input(ui, input, s, r, label, field);
                }
                let save = shadcn::button(
                    ui,
                    parts.footer,
                    "Save changes",
                    Variant::Default,
                    Size::Default,
                );
                input.on_click(save, |s: &mut State, _, _| s.sc.sheet = false);
                let close =
                    shadcn::button(ui, parts.footer, "Close", Variant::Outline, Size::Default);
                input.on_click(close, |s: &mut State, _, _| s.sc.sheet = false);
            },
        );
    }

    // Drawer
    let p = section(
        ui,
        page,
        "Drawer",
        "A drawer up from the bottom: drag its handle to make it taller, lower, or put it away.",
    );
    let b = shadcn::button(ui, p, "Open Drawer", Variant::Outline, Size::Default);
    shadcn::opens(input, b, crate::sc!(drawer));
    shadcn::drawer(
        input,
        crate::sc!(drawer),
        "Move Goal",
        "Set your daily activity goal.",
        |ui, input, s, parts| {
            let r = ui.add_tw(parts.content, "flex items-center justify-center gap-4");
            let minus = shadcn::button_with_icon(
                ui,
                r,
                Icon::Minus,
                "Decrease",
                Variant::Outline,
                Size::Icon,
            );
            let n = ui.add_tw(r, "text-7xl font-bold");
            let t = ui.add_text(n, format!("{}", s.sc.volume as i32 * 10));
            let plus = shadcn::button_with_icon(
                ui,
                r,
                Icon::Plus,
                "Increase",
                Variant::Outline,
                Size::Icon,
            );
            input.on_click(minus, |s: &mut State, _, _| {
                s.sc.volume = (s.sc.volume - 1.0).max(0.0)
            });
            input.on_click(plus, |s: &mut State, _, _| {
                s.sc.volume = (s.sc.volume + 1.0).min(100.0)
            });
            input.on_after_dispatch(move |_, ui, s: &mut State| {
                if !ui.contains(t) {
                    return false;
                }
                ui.set_text(t, format!("{}", s.sc.volume as i32 * 10));
                true
            });
            let c = ui.add_tw(parts.content, "text-center text-xs text-muted-foreground");
            ui.add_text(c, "CALORIES/DAY");
            let b = shadcn::button(ui, parts.footer, "Submit", Variant::Default, Size::Default);
            input.on_click(b, |s: &mut State, _, _| s.sc.drawer = false);
            let b = shadcn::button(ui, parts.footer, "Cancel", Variant::Outline, Size::Default);
            input.on_click(b, |s: &mut State, _, _| s.sc.drawer = false);
        },
    );

    // Popover
    let p = section(
        ui,
        page,
        "Popover",
        "Displays rich content in a portal, triggered by a button.",
    );
    let b = shadcn::button(ui, p, "Open popover", Variant::Outline, Size::Default);
    shadcn::popover(
        input,
        b,
        crate::sc!(popover),
        "Dimensions",
        shadcn::Align::Start,
        |ui, input, s, panel| {
            let h = ui.add_tw(panel, "flex flex-col gap-2");
            let t = ui.add_tw(h, "font-medium leading-none");
            ui.add_text(t, "Dimensions");
            let d = ui.add_tw(h, "text-sm text-muted-foreground");
            ui.add_text(d, "Set the dimensions for the layer.");
            for (label, field) in [("Width", crate::sc!(width)), ("Height", crate::sc!(height))] {
                let r = ui.add_tw(panel, "grid grid-cols-3 items-center gap-4");
                shadcn::label(ui, r, label);
                let f = shadcn::input(ui, input, s, r, label, field);
                ui.tw(f, "col-span-2 h-8");
            }
        },
    );

    // Tooltip
    let p = section(ui, page, "Tooltip", "A popup that displays information related to an element when the element receives keyboard focus or the mouse hovers over it.");
    let b = shadcn::button(ui, p, "Hover", Variant::Outline, Size::Default);
    shadcn::tooltip(input, b, "Add to library");

    // Hover Card
    let p = section(
        ui,
        page,
        "Hover Card",
        "For sighted users to preview content available behind a link.",
    );
    let l = shadcn::button(ui, p, "@nextjs", Variant::Link, Size::Default);
    shadcn::hover_card(input, l, |ui, card| {
        let r = ui.add_tw(card, "flex gap-4");
        let a = ui.add_tw(r, "flex size-10 shrink-0 items-center justify-center rounded-full bg-muted text-sm font-medium");
        ui.add_text(a, "VC");
        let c = ui.add_tw(r, "flex flex-col gap-1");
        let t = ui.add_tw(c, "text-sm font-semibold");
        ui.add_text(t, "@nextjs");
        let d = ui.add_tw(c, "text-sm whitespace-normal");
        ui.add_text(
            d,
            "The React Framework – created and maintained by @vercel.",
        );
        let j = ui.add_tw(c, "text-xs text-muted-foreground");
        ui.add_text(j, "Joined December 2021");
    });
}

fn picked(s: &mut State, id: &str) {
    s.sc.picked = id.to_owned();
    s.sc.presses += 1;
    s.sc.pressed = id.to_owned();
}

fn menus(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    use threers_ui::menu::MenuItem;
    let account = || {
        vec![
            MenuItem::Header("My Account".into()),
            MenuItem::action("Profile", "Profile").shortcut("⇧⌘P"),
            MenuItem::action("Billing", "Billing").shortcut("⌘B"),
            MenuItem::action("Settings", "Settings").shortcut("⌘S"),
            MenuItem::separator(),
            MenuItem::Submenu {
                label: "Invite users".into(),
                items: vec![
                    MenuItem::action("Email", "Email"),
                    MenuItem::action("Message", "Message"),
                ],
            },
            MenuItem::action("API", "API").disabled(true),
            MenuItem::separator(),
            MenuItem::action("Log out", "Log out")
                .shortcut("⇧⌘Q")
                .destructive(true),
        ]
    };

    // Dropdown Menu
    let p = section(ui, page, "Dropdown Menu", "Displays a menu to the user, such as a set of actions or functions, triggered by a button. Up and down, right into a submenu, Enter, Escape.");
    let b = shadcn::button(ui, p, "Open", Variant::Outline, Size::Default);
    shadcn::dropdown_menu(
        ui,
        input,
        b,
        move |_| account(),
        |s: &mut State, _, id| picked(s, id),
    );

    // Context Menu
    let p = section(ui, page, "Context Menu", "Displays a menu to the user, such as a set of actions or functions, on a right click (or a finger held).");
    let area = ui.add_tw(p, "flex h-[150px] w-[300px] items-center justify-center rounded-md border border-dashed text-sm");
    ui.add_text(area, "Right click here");
    shadcn::context_menu(
        ui,
        input,
        area,
        |_| {
            vec![
                MenuItem::action("Back", "Back").shortcut("⌘["),
                MenuItem::action("Forward", "Forward")
                    .shortcut("⌘]")
                    .disabled(true),
                MenuItem::action("Reload", "Reload").shortcut("⌘R"),
                MenuItem::separator(),
                MenuItem::action("Show Bookmarks", "Show Bookmarks").checked(true),
                MenuItem::action("Show Full URLs", "Show Full URLs"),
            ]
        },
        |s: &mut State, _, id| picked(s, id),
    );

    // Menubar
    let p = section(ui, page, "Menubar", "A visually persistent menu common in desktop applications that provides quick access to a consistent set of commands. The arrows move between its menus.");
    shadcn::menubar(
        ui,
        input,
        p,
        vec![
            (
                "File".into(),
                vec![
                    MenuItem::action("New Tab", "New Tab").shortcut("⌘T"),
                    MenuItem::action("New Window", "New Window").shortcut("⌘N"),
                    MenuItem::separator(),
                    MenuItem::action("Print", "Print…").shortcut("⌘P"),
                ],
            ),
            (
                "Edit".into(),
                vec![
                    MenuItem::action("Undo", "Undo").shortcut("⌘Z"),
                    MenuItem::action("Redo", "Redo").shortcut("⇧⌘Z"),
                    MenuItem::separator(),
                    MenuItem::action("Cut", "Cut"),
                    MenuItem::action("Copy", "Copy"),
                    MenuItem::action("Paste", "Paste"),
                ],
            ),
            (
                "View".into(),
                vec![
                    MenuItem::action("Bookmarks", "Always Show Bookmarks Bar").checked(true),
                    MenuItem::action("Full URLs", "Always Show Full URLs"),
                ],
            ),
            (
                "Profiles".into(),
                vec![
                    MenuItem::action("Andy", "Andy"),
                    MenuItem::action("Benoit", "Benoit").checked(true),
                    MenuItem::action("Luis", "Luis"),
                ],
            ),
        ],
        |s: &mut State, _, id| picked(s, id),
    );

    // Select
    let p = section(
        ui,
        page,
        "Select",
        "Displays a list of options for the user to pick from, triggered by a button.",
    );
    shadcn::select(
        ui,
        input,
        state,
        p,
        "Fruit",
        "Select a fruit",
        &["Apple", "Banana", "Blueberry", "Grapes", "Pineapple"],
        crate::sc!(fruit),
    );

    // Combobox
    let p = section(ui, page, "Combobox", "Autocomplete input and command palette with a list of suggestions: type to narrow, the arrows and Enter to pick.");
    shadcn::combobox(
        ui,
        input,
        state,
        p,
        "Framework",
        "Select framework...",
        "Search framework...",
        &["Next.js", "SvelteKit", "Nuxt.js", "Remix", "Astro"],
        crate::sc!(framework),
    );

    // Command
    let p = section(
        ui,
        page,
        "Command",
        "Fast, composable command menu: a search over groups of commands.",
    );
    let box_ = ui.add_tw(p, "flex w-full max-w-[450px] rounded-lg border shadow-md");
    shadcn::command(
        ui,
        input,
        state,
        box_,
        "Type a command or search...",
        vec![
            (
                "Suggestions".into(),
                vec![
                    shadcn::CommandItem::new("Calendar", "Calendar").icon(Icon::Info),
                    shadcn::CommandItem::new("Search Emoji", "Search Emoji").icon(Icon::Search),
                    shadcn::CommandItem::new("Calculator", "Calculator")
                        .icon(Icon::Plus)
                        .disabled(true),
                ],
            ),
            (
                "Settings".into(),
                vec![
                    shadcn::CommandItem::new("Profile", "Profile").shortcut("⌘P"),
                    shadcn::CommandItem::new("Billing", "Billing").shortcut("⌘B"),
                    shadcn::CommandItem::new("Settings", "Settings").shortcut("⌘S"),
                ],
            ),
        ],
        crate::sc!(query),
        |s: &mut State, id| picked(s, id),
    );
}

fn navigation(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    // Tabs
    let p = section(ui, page, "Tabs", "A set of layered sections of content, known as tab panels, that are displayed one at a time. The arrows move between the tabs.");
    let c = column(ui, p, "w-full max-w-sm");
    let (_, _, panels) = shadcn::tabs(
        ui,
        input,
        state,
        c,
        &["Account", "Password"],
        crate::sc!(tab),
    );
    for (panel, (title, about, fields)) in panels.into_iter().zip([
        (
            "Account",
            "Make changes to your account here. Click save when you're done.",
            ["Name", "Username"],
        ),
        (
            "Password",
            "Change your password here. After saving, you'll be logged out.",
            ["Current password", "New password"],
        ),
    ]) {
        let card = shadcn::card(ui, panel, title, about);
        for f in fields {
            let r = ui.add_tw(card.content, "flex flex-col gap-3");
            shadcn::label(ui, r, f);
            shadcn::input(ui, input, state, r, f, crate::sc!(username));
        }
        let b = shadcn::button(
            ui,
            card.footer,
            "Save changes",
            Variant::Default,
            Size::Default,
        );
        pressed(input, b, "Save changes");
    }

    // Accordion
    let p = section(
        ui,
        page,
        "Accordion",
        "A vertically stacked set of interactive headings that each reveal a section of content.",
    );
    let c = column(ui, p, "w-full max-w-md");
    shadcn::accordion(ui, input, state, c, &[
        ("Product Information", "Our flagship product combines cutting-edge technology with sleek design. Built with premium materials, it offers unparalleled performance and reliability."),
        ("Shipping Details", "We offer worldwide shipping through trusted courier partners. Standard delivery takes 3-5 business days, while express shipping ensures delivery within 1-2 business days."),
        ("Return Policy", "We stand behind our products with a comprehensive 30-day return policy. If you're not completely satisfied, simply return the item in its original condition."),
    ], false, crate::sc!(faq));

    // Collapsible
    let p = section(
        ui,
        page,
        "Collapsible",
        "An interactive component which expands and collapses a panel.",
    );
    let c = column(ui, p, "w-[350px] gap-2");
    let head = ui.add_tw(c, "flex items-center justify-between gap-4 px-4");
    let t = ui.add_tw(head, "text-sm font-semibold");
    ui.add_text(t, "@peduarte starred 3 repositories");
    let toggle = shadcn::button_with_icon(
        ui,
        head,
        Icon::ChevronsUpDown,
        "Toggle",
        Variant::Ghost,
        Size::Icon,
    );
    ui.tw(toggle, "size-8");
    let first = ui.add_tw(c, "rounded-md border px-4 py-2 font-mono text-sm");
    ui.add_text(first, "@radix-ui/primitives");
    let more = ui.add_tw(c, "flex flex-col gap-2");
    for r in ["@radix-ui/colors", "@stitches/react"] {
        let b = ui.add_tw(more, "rounded-md border px-4 py-2 font-mono text-sm");
        ui.add_text(b, r);
    }
    shadcn::collapsible(ui, input, state, toggle, more, crate::sc!(more));

    // Breadcrumb
    let p = section(
        ui,
        page,
        "Breadcrumb",
        "Displays the path to the current resource using a hierarchy of links.",
    );
    shadcn::breadcrumb(
        ui,
        input,
        p,
        &["Home", "", "Components", "Breadcrumb"],
        |s: &mut State, i| {
            s.sc.presses += 1;
            s.sc.pressed = ["Home", "More", "Components"][i].into();
        },
    );

    // Pagination
    let p = section(
        ui,
        page,
        "Pagination",
        "Pagination with page navigation, next and previous links.",
    );
    shadcn::pagination(ui, input, state, p, 10, crate::sc!(page));

    // Navigation Menu
    let p = section(
        ui,
        page,
        "Navigation Menu",
        "A collection of links for navigating websites.",
    );
    shadcn::navigation_menu(
        ui,
        input,
        p,
        &["Getting started", "Components"],
        &["Docs"],
        |ui, input, _, i, panel| {
            let links: &[(&str, &str)] = if i == 0 {
                &[
                    (
                        "Introduction",
                        "Re-usable components built using Radix UI and Tailwind CSS.",
                    ),
                    (
                        "Installation",
                        "How to install dependencies and structure your app.",
                    ),
                    ("Typography", "Styles for headings, paragraphs, lists...etc"),
                ]
            } else {
                &[("Alert Dialog", "A modal dialog that interrupts the user with important content and expects a response."), ("Hover Card", "For sighted users to preview content available behind a link."), ("Progress", "Displays an indicator showing the completion progress of a task."), ("Tabs", "A set of layered sections of content that are displayed one at a time.")]
            };
            for (title, about) in links {
                let t = title.to_string();
                shadcn::navigation_link(ui, input, panel, title, about, move |s: &mut State| {
                    s.sc.presses += 1;
                    s.sc.pressed = t.clone();
                });
            }
        },
        |s: &mut State, _| {
            s.sc.presses += 1;
            s.sc.pressed = "Docs".into();
        },
    );

    // Sidebar
    let p = section(ui, page, "Sidebar", "A composable, themeable and customizable sidebar component: press the panel button (or Ctrl/⌘ B) to fold it to its icons.");
    let items: &[(Icon, &str)] = &[
        (Icon::Info, "Home"),
        (Icon::Search, "Search"),
        (Icon::Check, "Inbox"),
        (Icon::Grip, "Settings"),
    ];
    let projects: &[(Icon, &str)] = &[
        (Icon::PanelLeft, "Design Engineering"),
        (Icon::ArrowRight, "Sales & Marketing"),
        (Icon::Plus, "Travel"),
    ];
    let parts = shadcn::sidebar(
        ui,
        input,
        state,
        p,
        &[("Application", items), ("Projects", projects)],
        crate::sc!(nav),
        crate::sc!(folded),
    );
    let brand = ui.add_tw(
        parts.header,
        "flex items-center gap-2 p-2 text-sm font-semibold",
    );
    ui.add_text(brand, "Acme Inc");
    let who = ui.add_tw(
        parts.footer,
        "flex flex-col p-2 text-xs text-muted-foreground",
    );
    ui.add_text(who, "shadcn · m@example.com");
    let body = ui.add_tw(parts.inset, "flex flex-1 flex-col gap-4 p-4");
    let grid = ui.add_tw(body, "grid grid-cols-3 gap-4");
    for _ in 0..3 {
        ui.add_tw(grid, "h-24 rounded-xl bg-muted/50");
    }
    ui.add_tw(body, "min-h-[160px] flex-1 rounded-xl bg-muted/50");
}

fn display(ui: &mut Ui, input: &mut Input<State>, page: NodeId) {
    use shadcn::Type;
    // Card
    let p = section(
        ui,
        page,
        "Card",
        "Displays a card with header, content, and footer.",
    );
    let c = shadcn::card(
        ui,
        p,
        "Login to your account",
        "Enter your email below to login to your account",
    );
    ui.tw(c.card, "w-full max-w-sm");
    let up = shadcn::button(ui, c.action, "Sign Up", Variant::Link, Size::Default);
    pressed(input, up, "Sign Up");
    for (f, hint) in [("Email", "m@example.com"), ("Password", "")] {
        let r = ui.add_tw(c.content, "flex flex-col gap-2");
        shadcn::label(ui, r, f);
        let l = ui.add_tw(r, "input text-muted-foreground items-center text-sm");
        ui.add_text(l, hint);
    }
    ui.tw(c.footer, "flex-col");
    let b = shadcn::button(ui, c.footer, "Login", Variant::Default, Size::Default);
    ui.tw(b, "w-full");
    pressed(input, b, "Login");
    let b = shadcn::button(
        ui,
        c.footer,
        "Login with Google",
        Variant::Outline,
        Size::Default,
    );
    ui.tw(b, "w-full");
    pressed(input, b, "Login with Google");

    // Alert
    let p = section(ui, page, "Alert", "Displays a callout for user attention.");
    let col = column(ui, p, "w-full max-w-xl gap-4");
    shadcn::alert(
        ui,
        col,
        Some(Icon::Check),
        "Success! Your changes have been saved",
        "This is an alert with icon, title and description.",
        false,
    );
    shadcn::alert(
        ui,
        col,
        Some(Icon::Alert),
        "Unable to process your payment.",
        "Please verify your billing information and try again.",
        true,
    );

    // Avatar
    let p = section(
        ui,
        page,
        "Avatar",
        "An image element with a fallback for representing the user.",
    );
    let r = row(ui, p);
    shadcn::avatar(ui, r, "CN", "shadcn", 32.0);
    shadcn::avatar(ui, r, "ER", "evilrabbit", 40.0);
    shadcn::avatar_group(
        ui,
        r,
        &[("CN", "shadcn"), ("LR", "leerob"), ("ER", "evilrabbit")],
        32.0,
    );

    // Skeleton
    let p = section(
        ui,
        page,
        "Skeleton",
        "Use to show a placeholder while content is loading.",
    );
    let r = row(ui, p);
    shadcn::skeleton(ui, r, "size-12 rounded-full");
    let col = column(ui, r, "gap-2");
    shadcn::skeleton(ui, col, "h-4 w-[250px]");
    shadcn::skeleton(ui, col, "h-4 w-[200px]");

    // Separator
    let p = section(
        ui,
        page,
        "Separator",
        "Visually or semantically separates content.",
    );
    let col = column(ui, p, "gap-1");
    let t = ui.add_tw(col, "text-sm leading-none font-medium");
    ui.add_text(t, "Radix Primitives");
    let t = ui.add_tw(col, "text-sm text-muted-foreground");
    ui.add_text(t, "An open-source UI component library.");
    let sep = shadcn::separator(ui, col, false);
    ui.tw(sep, "my-4");
    let r = ui.add_tw(col, "flex h-5 items-center gap-4 text-sm");
    for (i, w) in ["Blog", "Docs", "Source"].into_iter().enumerate() {
        if i > 0 {
            shadcn::separator(ui, r, true);
        }
        ui.add_text(r, w);
    }

    // Aspect Ratio
    let p = section(
        ui,
        page,
        "Aspect Ratio",
        "Displays content within a desired ratio: this box stays 16 by 9 as it is sized across.",
    );
    let col = column(ui, p, "w-[450px]");
    let b = shadcn::aspect_ratio(ui, col, 16.0 / 9.0);
    ui.tw(
        b,
        "rounded-lg bg-muted items-center justify-center flex text-sm text-foreground/70",
    );
    ui.add_text(b, "16 / 9");

    // Scroll Area
    let p = section(
        ui,
        page,
        "Scroll Area",
        "Augments native scroll functionality for custom, cross-browser styling.",
    );
    let a = shadcn::scroll_area(ui, p, "h-72 w-48 rounded-md border");
    let inner = ui.add_tw(a, "flex flex-col p-4");
    let t = ui.add_tw(inner, "mb-4 text-sm leading-none font-medium");
    ui.add_text(t, "Tags");
    for i in (1..=50).rev() {
        let t = ui.add_tw(inner, "text-sm");
        ui.add_text(t, format!("v1.2.0-beta.{i}"));
        let sep = shadcn::separator(ui, inner, false);
        ui.tw(sep, "my-2");
    }

    // Empty
    let p = section(
        ui,
        page,
        "Empty",
        "Use the Empty component to display an empty state.",
    );
    let e = shadcn::empty(
        ui,
        p,
        Icon::PanelLeft,
        "No Projects Yet",
        "You haven't created any projects yet. Get started by creating your first project.",
    );
    let r = ui.add_tw(e, "flex gap-2");
    let b = shadcn::button(ui, r, "Create Project", Variant::Default, Size::Default);
    pressed(input, b, "Create Project");
    let b = shadcn::button(ui, r, "Import Project", Variant::Outline, Size::Default);
    pressed(input, b, "Import Project");

    // Item
    let p = section(
        ui,
        page,
        "Item",
        "A versatile component that you can use to display any content.",
    );
    let col = column(ui, p, "w-full max-w-md gap-4");
    let it = shadcn::item(
        ui,
        col,
        "Basic Item",
        "A simple item with title and description.",
        true,
    );
    let b = shadcn::button(ui, it.actions, "Action", Variant::Outline, Size::Sm);
    pressed(input, b, "Action");
    let it = shadcn::item(ui, col, "Your profile has been verified.", "", true);
    shadcn::icon(ui, it.media, Icon::Check, 20.0);
    shadcn::icon(ui, it.actions, Icon::ChevronRight, 16.0);

    // Typography
    let p = section(
        ui,
        page,
        "Typography",
        "Styles for headings, paragraphs, lists...etc",
    );
    let col = column(ui, p, "w-full max-w-2xl gap-4");
    shadcn::typography(
        ui,
        col,
        Type::H1,
        "Taxing Laughter: The Joke Tax Chronicles",
    );
    shadcn::typography(
        ui,
        col,
        Type::Lead,
        "A modal dialog that interrupts the user with important content and expects a response.",
    );
    shadcn::typography(ui, col, Type::H2, "The People of the Kingdom");
    shadcn::typography(ui, col, Type::P, "Once upon a time, in a far-off land, there was a very lazy king who spent all day lounging on his throne.");
    shadcn::typography(ui, col, Type::Blockquote, "\"After all,\" he said, \"everyone enjoys a good joke, so it's only fair that they should pay for the privilege.\"");
    shadcn::typography(ui, col, Type::H3, "The Joke Tax");
    shadcn::typography(ui, col, Type::H4, "People stopped telling jokes");
    shadcn::typography(ui, col, Type::InlineCode, "@radix-ui/react-alert-dialog");
    shadcn::typography(ui, col, Type::Large, "Are you absolutely sure?");
    shadcn::typography(ui, col, Type::Small, "Email address");
    shadcn::typography(ui, col, Type::Muted, "Enter your email address.");

    // Sonner
    let p = section(
        ui,
        page,
        "Sonner",
        "An opinionated toast component: it shows in the bottom right corner for a few seconds.",
    );
    let b = shadcn::button(ui, p, "Show Toast", Variant::Outline, Size::Default);
    input.on_click(b, |s: &mut State, _, _| {
        s.sc.toasts.push(
            shadcn::Toast::new("Event has been created")
                .description("Sunday, December 03, 2023 at 9:00 AM")
                .action("Undo", "undo"),
        );
    });
    shadcn::toaster(ui, input, crate::sc!(toasts), |s: &mut State, id| {
        s.sc.presses += 1;
        s.sc.pressed = id.into();
    });
}

fn data(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    use shadcn::Column;
    let today = crate::more::today();
    let cells = |rows: &[[&str; 4]]| -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| r.iter().map(|c| c.to_string()).collect())
            .collect()
    };

    // Calendar
    let p = section(ui, page, "Calendar", "A date field component that allows users to enter and edit a date. The arrows move by days and weeks, Page Up and Down by months.");
    let c = shadcn::calendar(ui, input, state, p, crate::sc!(day), today);
    ui.tw(c, "rounded-md border shadow-sm");

    // Date Picker
    let p = section(
        ui,
        page,
        "Date Picker",
        "A date picker component: a button that opens a calendar.",
    );
    shadcn::date_picker(
        ui,
        input,
        state,
        p,
        "Date",
        "Pick a date",
        crate::sc!(date),
        today,
    );

    // Table
    let p = section(ui, page, "Table", "A responsive table component.");
    let col = column(ui, p, "w-full max-w-2xl");
    shadcn::table(
        ui,
        col,
        "A list of your recent invoices.",
        &[
            Column::new("Invoice").width(100.0),
            Column::new("Status"),
            Column::new("Method"),
            Column::new("Amount").right(),
        ],
        &cells(&[
            ["INV001", "Paid", "Credit Card", "$250.00"],
            ["INV002", "Pending", "PayPal", "$150.00"],
            ["INV003", "Unpaid", "Bank Transfer", "$350.00"],
            ["INV004", "Paid", "Credit Card", "$450.00"],
        ]),
        Some(&[
            "Total".into(),
            String::new(),
            String::new(),
            "$1,200.00".into(),
        ]),
    );

    // Data Table
    let p = section(
        ui,
        page,
        "Data Table",
        "A table that filters, sorts by its headings, selects rows and pages.",
    );
    let col = column(ui, p, "w-full max-w-2xl");
    let rows = cells(&[
        ["Success", "ken99@example.com", "Card", "$316.00"],
        ["Success", "abe45@example.com", "PayPal", "$242.00"],
        ["Processing", "monserrat44@example.com", "Card", "$837.00"],
        ["Success", "silas22@example.com", "Transfer", "$874.00"],
        ["Failed", "carmella@example.com", "Card", "$721.00"],
        ["Pending", "ada@example.com", "Card", "$1,000.00"],
        ["Success", "grace@example.com", "PayPal", "$95.00"],
    ]);
    shadcn::data_table(
        ui,
        input,
        state,
        col,
        "Payments",
        vec![
            Column::new("Status").width(110.0),
            Column::new("Email").sortable(),
            Column::new("Method").width(100.0),
            Column::new("Amount").right().sortable().width(110.0),
        ],
        std::rc::Rc::new(rows),
        1,
        5,
        crate::sc!(payments),
    );

    // Input OTP
    let p = section(
        ui,
        page,
        "Input OTP",
        "Accessible one-time password component: type, and each box fills in turn.",
    );
    shadcn::input_otp(
        ui,
        input,
        state,
        p,
        "One-time code",
        &[3, 3],
        crate::sc!(code),
    );

    // Input Group
    let p = section(
        ui,
        page,
        "Input Group",
        "Display additional information or actions in an input.",
    );
    let col = column(ui, p, "w-full max-w-sm");
    let g = shadcn::input_group(
        ui,
        input,
        state,
        col,
        "Search...",
        Some(Icon::Search),
        crate::sc!(search),
    );
    ui.add_text(g.end, "12 results");

    // Resizable
    let p = section(
        ui,
        page,
        "Resizable",
        "Resizable panel groups and layouts: drag the line, or move it with the arrows.",
    );
    let panes = ui.add_tw(p, "flex h-[200px] w-[450px] rounded-lg border");
    let sp = shadcn::resizable(ui, input, panes, false, 220.0, 80.0, true);
    for (pane, name) in [(sp.first, "One"), (sp.second, "Two")] {
        let b = ui.add_tw(
            pane,
            "flex h-[198px] w-full items-center justify-center font-semibold",
        );
        ui.add_text(b, name);
    }

    // Carousel
    let p = section(
        ui,
        page,
        "Carousel",
        "A carousel that slides, by its buttons or the arrows.",
    );
    let col = column(ui, p, "w-[280px]");
    for (i, s) in shadcn::carousel(ui, input, state, col, 5, crate::sc!(slide))
        .into_iter()
        .enumerate()
    {
        let c = ui.add_tw(s, "flex h-[240px] w-full items-center justify-center rounded-xl border bg-card text-4xl font-semibold");
        ui.add_text(c, (i + 1).to_string());
    }

    // Chart
    let p = section(
        ui,
        page,
        "Chart",
        "Beautiful charts, in shadcn's chart colours.",
    );
    let col = column(ui, p, "w-full max-w-lg");
    shadcn::chart(
        ui,
        input,
        col,
        "Bar Chart - Multiple",
        "January - June 2024",
        &["Jan", "Feb", "Mar", "Apr", "May", "Jun"],
        &[
            threers_ui::charts::Series::new("Desktop", [186.0, 305.0, 237.0, 73.0, 209.0, 214.0]),
            threers_ui::charts::Series::new("Mobile", [80.0, 200.0, 120.0, 190.0, 130.0, 140.0]),
        ],
        &threers_ui::charts::ChartStyle::default(),
    );
}
