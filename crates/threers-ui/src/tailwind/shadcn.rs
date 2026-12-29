//! shadcn/ui's look: its neutral theme and its components as classes.

use super::theme::{parse_color, Paint, Tailwind};

/// shadcn/ui's neutral theme (its `:root` and `.dark` variables): name,
/// light, dark.
const COLORS: [(&str, &str, &str); 31] = [
    ("background", "oklch(1 0 0)", "oklch(0.145 0 0)"),
    ("foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("card", "oklch(1 0 0)", "oklch(0.205 0 0)"),
    ("card-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("popover", "oklch(1 0 0)", "oklch(0.205 0 0)"),
    ("popover-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("primary", "oklch(0.205 0 0)", "oklch(0.922 0 0)"),
    ("primary-foreground", "oklch(0.985 0 0)", "oklch(0.205 0 0)"),
    ("secondary", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    (
        "secondary-foreground",
        "oklch(0.205 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("muted", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    ("muted-foreground", "oklch(0.556 0 0)", "oklch(0.708 0 0)"),
    ("accent", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    ("accent-foreground", "oklch(0.205 0 0)", "oklch(0.985 0 0)"),
    (
        "destructive",
        "oklch(0.577 0.245 27.325)",
        "oklch(0.704 0.191 22.216)",
    ),
    ("border", "oklch(0.922 0 0)", "oklch(1 0 0 / 10%)"),
    ("input", "oklch(0.922 0 0)", "oklch(1 0 0 / 15%)"),
    ("ring", "oklch(0.708 0 0)", "oklch(0.556 0 0)"),
    (
        "chart-1",
        "oklch(0.646 0.222 41.116)",
        "oklch(0.488 0.243 264.376)",
    ),
    (
        "chart-2",
        "oklch(0.6 0.118 184.704)",
        "oklch(0.696 0.17 162.48)",
    ),
    (
        "chart-3",
        "oklch(0.398 0.07 227.392)",
        "oklch(0.769 0.188 70.08)",
    ),
    (
        "chart-4",
        "oklch(0.828 0.189 84.429)",
        "oklch(0.627 0.265 303.9)",
    ),
    (
        "chart-5",
        "oklch(0.769 0.188 70.08)",
        "oklch(0.645 0.246 16.439)",
    ),
    ("sidebar", "oklch(0.985 0 0)", "oklch(0.205 0 0)"),
    ("sidebar-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    (
        "sidebar-primary",
        "oklch(0.205 0 0)",
        "oklch(0.488 0.243 264.376)",
    ),
    (
        "sidebar-primary-foreground",
        "oklch(0.985 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("sidebar-accent", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    (
        "sidebar-accent-foreground",
        "oklch(0.205 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("sidebar-border", "oklch(0.922 0 0)", "oklch(1 0 0 / 10%)"),
    ("sidebar-ring", "oklch(0.708 0 0)", "oklch(0.556 0 0)"),
];

/// Its components, as their recipes give them (what this UI has no
/// property for, such as `aria-*` and SVG sizing, left out). A variant or
/// size goes after the base class: `button button-outline button-sm`.
const COMPONENTS: &[(&str, &str)] = &[
    ("page", "bg-background text-foreground"),
    (
        "button",
        "inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium \
         transition-all outline-none select-none h-9 px-4 py-2 bg-primary text-primary-foreground shadow-xs \
         hover:bg-primary/90 focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 \
         disabled:pointer-events-none disabled:opacity-50",
    ),
    (
        "button-destructive",
        "bg-destructive text-white shadow-xs hover:bg-destructive/90 focus-visible:ring-destructive/20 \
         dark:focus-visible:ring-destructive/40 dark:bg-destructive/60",
    ),
    (
        "button-outline",
        "border bg-background text-foreground shadow-xs hover:bg-accent hover:text-accent-foreground \
         dark:bg-input/30 dark:border-input dark:hover:bg-input/50",
    ),
    ("button-secondary", "bg-secondary text-secondary-foreground shadow-xs hover:bg-secondary/80"),
    ("button-ghost", "bg-transparent text-foreground shadow-none hover:bg-accent hover:text-accent-foreground dark:hover:bg-accent/50"),
    ("button-link", "bg-transparent text-primary shadow-none hover:bg-transparent hover:underline"),
    ("button-sm", "h-8 gap-1.5 px-3 py-0"),
    ("button-lg", "h-10 px-6 py-0"),
    ("button-icon", "size-9 p-0"),
    ("card", "flex flex-col gap-6 rounded-xl border bg-card py-6 text-card-foreground shadow-sm"),
    ("card-header", "flex flex-col gap-1.5 px-6"),
    ("card-title", "font-semibold leading-none"),
    ("card-description", "text-sm text-muted-foreground whitespace-normal"),
    ("card-content", "px-6"),
    ("card-footer", "flex items-center px-6"),
    (
        "input",
        "flex h-9 w-full min-w-0 rounded-md border border-input bg-transparent px-3 py-1 text-base shadow-xs \
         transition-all outline-none md:text-sm dark:bg-input/30 focus-visible:border-ring focus-visible:ring-[3px] \
         focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50",
    ),
    (
        "textarea",
        "flex min-h-16 w-full rounded-md border border-input bg-transparent px-3 py-2 text-base shadow-xs \
         transition-all outline-none md:text-sm dark:bg-input/30 focus-visible:border-ring focus-visible:ring-[3px] \
         focus-visible:ring-ring/50 disabled:opacity-50",
    ),
    ("label", "flex items-center gap-2 text-sm font-medium leading-none select-none"),
    (
        "badge",
        "inline-flex w-fit shrink-0 items-center justify-center gap-1 overflow-hidden whitespace-nowrap rounded-md \
         border border-transparent bg-primary px-2 py-0.5 text-xs font-medium text-primary-foreground transition-all",
    ),
    ("badge-secondary", "border-transparent bg-secondary text-secondary-foreground"),
    ("badge-destructive", "border-transparent bg-destructive text-white dark:bg-destructive/60"),
    ("badge-outline", "border-border bg-transparent text-foreground"),
    ("separator", "h-px w-full shrink-0 bg-border"),
    ("separator-vertical", "h-full w-px shrink-0 bg-border"),
    ("skeleton", "rounded-md bg-accent"),
    ("alert", "relative flex w-full flex-col gap-0.5 rounded-lg border bg-card px-4 py-3 text-sm text-card-foreground"),
    ("alert-destructive", "text-destructive"),
    ("alert-title", "font-medium leading-none"),
    ("alert-description", "text-sm text-muted-foreground whitespace-normal"),
    ("tabs-list", "inline-flex h-9 w-fit items-center justify-center rounded-lg bg-muted p-[3px] text-muted-foreground"),
    (
        "tabs-trigger",
        "inline-flex h-full flex-1 items-center justify-center gap-1.5 rounded-md border border-transparent px-2 py-1 \
         text-sm font-medium whitespace-nowrap text-foreground transition-all focus-visible:border-ring \
         focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50 \
         dark:text-muted-foreground",
    ),
    ("tabs-trigger-active", "bg-background shadow-sm dark:border-input dark:bg-input/30 dark:text-foreground"),
    ("tooltip", "w-fit rounded-md bg-foreground px-3 py-1.5 text-xs text-background"),
    ("popover", "w-72 rounded-md border bg-popover p-4 text-popover-foreground shadow-md"),
    ("dialog", "flex w-full max-w-lg flex-col gap-4 rounded-lg border bg-background p-6 shadow-lg"),
    ("progress", "relative h-2 w-full overflow-hidden rounded-full bg-primary/20"),
    ("progress-indicator", "h-full bg-primary transition-all"),
    (
        // (shadcn's muted text on muted is 4.3:1, under WCAG's 4.5)
        "kbd",
        "pointer-events-none inline-flex h-5 w-fit min-w-5 items-center justify-center gap-1 rounded-sm bg-muted \
         px-1 text-xs font-medium text-foreground/70 select-none",
    ),
    ("button-group", "flex w-fit items-stretch overflow-hidden rounded-md"),
    ("button-group-outline", "border border-input shadow-xs dark:border-input"),
    ("button-group-item", "rounded-none shadow-none focus-visible:ring-0 focus-visible:bg-accent"),
    (
        "control-row",
        "flex min-h-6 items-center gap-3 rounded-sm outline-none cursor-pointer focus-visible:ring-[3px] \
         focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50",
    ),
    (
        "checkbox",
        "flex size-4 shrink-0 items-center justify-center rounded-[4px] border border-input text-primary-foreground \
         shadow-xs transition-shadow outline-none cursor-pointer focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 \
         disabled:cursor-not-allowed disabled:opacity-50 dark:bg-input/30",
    ),
    ("checkbox-checked", "border-primary bg-primary dark:bg-primary"),
    (
        "switch",
        "flex h-[18px] w-8 shrink-0 items-center rounded-full border border-transparent bg-input shadow-xs \
         transition-all outline-none cursor-pointer focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 \
         disabled:cursor-not-allowed disabled:opacity-50 dark:bg-input/80",
    ),
    ("switch-checked", "bg-primary dark:bg-primary"),
    ("switch-thumb", "block size-4 shrink-0 rounded-full bg-background transition-all pointer-events-none dark:bg-foreground"),
    ("switch-thumb-checked", "ml-3.5 dark:bg-primary-foreground"),
    ("radio-group", "grid gap-3"),
    (
        "radio-group-item",
        "flex aspect-square size-4 shrink-0 items-center justify-center rounded-full border border-input shadow-xs \
         transition-all outline-none cursor-pointer focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 \
         disabled:cursor-not-allowed disabled:opacity-50 dark:bg-input/30",
    ),
    ("radio-group-indicator", "size-2 rounded-full bg-primary"),
    (
        "toggle",
        "inline-flex items-center justify-center gap-2 rounded-md bg-transparent text-sm font-medium whitespace-nowrap \
         transition-all outline-none cursor-pointer hover:bg-muted hover:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 \
         disabled:pointer-events-none disabled:opacity-50 h-9 min-w-9 px-2",
    ),
    ("toggle-outline", "border border-input shadow-xs hover:bg-accent hover:text-accent-foreground"),
    ("toggle-sm", "h-8 min-w-8 px-1.5"),
    ("toggle-lg", "h-10 min-w-10 px-2.5"),
    ("toggle-on", "bg-accent text-accent-foreground"),
    ("toggle-group", "flex w-fit items-center overflow-hidden rounded-md"),
    ("toggle-group-outline", "border border-input shadow-xs"),
    // (a box at least 24 px wide (WCAG 2.2's target) though shadcn's has
    // `min-w-0`: its icon items are as wide as they are tall)
    ("toggle-group-item", "flex-1 shrink-0 rounded-none shadow-none focus-visible:ring-0 focus-visible:bg-accent"),
    ("slider", "relative flex h-4 w-full items-center select-none cursor-pointer"),
    ("slider-track", "relative h-1.5 w-full grow overflow-hidden rounded-full bg-muted"),
    ("slider-range", "absolute left-0 top-0 h-full bg-primary"),
    (
        "slider-thumb-target",
        "group absolute -top-1 flex size-6 items-center justify-center outline-none \
         disabled:pointer-events-none disabled:opacity-50",
    ),
    (
        "slider-thumb",
        "block size-4 shrink-0 rounded-full border border-primary bg-white shadow-sm transition-shadow \
         hover:ring-4 hover:ring-ring/50 group-focus:ring-4 group-focus:ring-ring/50",
    ),
    ("field", "flex w-full flex-col gap-3"),
    ("field-description", "text-sm leading-normal font-normal text-muted-foreground whitespace-normal"),
    ("field-error", "text-sm font-normal text-destructive whitespace-normal"),
    ("dialog-header", "flex flex-col gap-2 text-center sm:text-left"),
    ("dialog-title", "text-lg leading-none font-semibold"),
    ("dialog-description", "text-sm text-muted-foreground whitespace-normal"),
    ("dialog-content", "flex flex-col gap-4"),
    ("dialog-footer", "flex flex-col-reverse gap-2 sm:flex-row sm:justify-end"),
    (
        "dialog-close",
        "absolute top-4 right-4 rounded-sm opacity-70 transition-opacity cursor-pointer outline-none hover:opacity-100 \
         focus-visible:ring-[3px] focus-visible:ring-ring/50",
    ),
    ("sheet", "flex flex-col gap-4 bg-background text-foreground shadow-lg"),
    ("sheet-header", "flex flex-col gap-1.5 p-4"),
    ("sheet-title", "font-semibold text-foreground"),
    ("sheet-description", "text-sm text-muted-foreground whitespace-normal"),
    ("sheet-content", "flex flex-col gap-4 px-4 grow"),
    ("sheet-footer", "flex flex-col gap-2 p-4"),
    ("drawer-header", "flex flex-col gap-1.5 p-4 text-center"),
    ("drawer-title", "font-semibold text-foreground"),
    ("drawer-description", "text-sm text-muted-foreground whitespace-normal"),
    ("drawer-content", "flex flex-col gap-4 px-4"),
    ("drawer-footer", "flex flex-col gap-2 p-4"),
    ("hover-card", "w-64 rounded-md border bg-popover p-4 text-popover-foreground shadow-md"),
    (
        "menu-content",
        "absolute flex flex-col min-w-32 max-h-[360px] overflow-x-hidden overflow-y-auto rounded-md border \
         bg-popover p-1 text-popover-foreground shadow-md",
    ),
    ("menu-item", "relative flex items-center gap-2 rounded-sm px-2 py-1.5 text-sm cursor-default select-none outline-none"),
    ("menu-item-highlighted", "bg-accent text-accent-foreground"),
    ("menu-separator", "-mx-1 my-1 h-px bg-border"),
    ("menu-label", "px-2 py-1.5 text-sm font-medium"),
    ("menu-shortcut", "grow flex justify-end pl-6 text-xs text-muted-foreground"),
    ("menubar", "flex h-9 w-fit items-center gap-1 rounded-md border bg-background p-1 shadow-xs"),
    ("menubar-trigger", "flex items-center rounded-sm px-2 py-1 text-sm font-medium outline-none select-none cursor-default hover:bg-accent focus-visible:bg-accent"),
    (
        "select-trigger",
        "flex h-9 w-fit min-w-[180px] items-center justify-between gap-2 rounded-md border border-input bg-transparent \
         px-3 py-2 text-sm whitespace-nowrap shadow-xs outline-none cursor-pointer focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 dark:bg-input/30 \
         dark:hover:bg-input/50 disabled:cursor-not-allowed disabled:opacity-50",
    ),
    ("select-content", "min-w-[180px]"),
    ("combobox-trigger", "w-[200px] justify-between"),
    ("command", "flex w-full flex-col overflow-hidden rounded-md bg-popover text-popover-foreground"),
    ("command-input-wrapper", "flex h-9 items-center gap-2 border-b px-3"),
    ("command-input", "flex h-10 w-full min-w-0 items-center bg-transparent py-3 text-sm outline-none cursor-text"),
    ("command-list", "flex flex-col max-h-[300px] overflow-x-hidden overflow-y-auto"),
    ("command-group", "flex flex-col p-1 text-foreground"),
    ("command-group-heading", "px-2 py-1.5 text-xs font-medium text-muted-foreground"),
    ("command-item", "relative flex items-center gap-2 rounded-sm px-2 py-1.5 text-sm cursor-default select-none outline-none"),
    ("command-item-selected", "bg-accent text-accent-foreground"),
    ("command-shortcut", "text-xs text-muted-foreground"),
    ("command-empty", "flex justify-center py-6 text-center text-sm"),
    ("accordion-item", "flex flex-col"),
    (
        "accordion-trigger",
        "flex flex-1 items-start justify-between gap-4 rounded-md py-4 text-left text-sm font-medium transition-all \
         outline-none cursor-pointer hover:underline focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50",
    ),
    ("accordion-content", "flex flex-col gap-4 pb-4 text-sm"),
    ("breadcrumb", "flex flex-wrap items-center gap-1.5 text-sm text-muted-foreground sm:gap-2.5"),
    ("breadcrumb-link", "flex min-h-6 items-center transition-colors cursor-pointer hover:text-foreground"),
    ("breadcrumb-page", "font-normal text-foreground"),
    ("breadcrumb-ellipsis", "flex size-9 items-center justify-center cursor-pointer"),
    ("pagination", "flex w-full items-center justify-center gap-1"),
    ("navigation-menu", "flex items-center gap-1"),
    (
        "navigation-menu-trigger",
        "inline-flex h-9 w-max items-center justify-center rounded-md bg-background px-4 py-2 text-sm font-medium \
         transition-all outline-none cursor-pointer hover:bg-accent hover:text-accent-foreground focus-visible:ring-[3px] \
         focus-visible:ring-ring/50",
    ),
    ("navigation-menu-content", "popover absolute grid w-[400px] gap-2 p-2 md:w-[500px] md:grid-cols-2"),
    ("navigation-menu-link", "flex flex-col gap-1 rounded-sm p-2 text-sm transition-all outline-none cursor-pointer hover:bg-accent hover:text-accent-foreground"),
    ("sidebar-wrapper", "flex w-full min-h-[480px] overflow-hidden rounded-xl border"),
    ("sidebar", "flex w-64 shrink-0 flex-col border-r bg-sidebar text-sidebar-foreground transition-all"),
    ("sidebar-collapsed", "w-12"),
    ("sidebar-header", "flex flex-col gap-2 p-2"),
    ("sidebar-content", "flex min-h-0 flex-1 flex-col gap-2 overflow-auto"),
    ("sidebar-group", "relative flex w-full min-w-0 flex-col p-2"),
    ("sidebar-group-label", "flex h-8 shrink-0 items-center rounded-md px-2 text-xs font-medium text-sidebar-foreground/70"),
    ("sidebar-menu", "flex w-full min-w-0 flex-col gap-1"),
    (
        "sidebar-menu-button",
        "flex h-8 w-full items-center gap-2 overflow-hidden rounded-md p-2 text-left text-sm whitespace-nowrap outline-none \
         cursor-pointer transition-all hover:bg-sidebar-accent hover:text-sidebar-accent-foreground \
         focus-visible:ring-2 focus-visible:ring-sidebar-ring",
    ),
    ("sidebar-menu-button-active", "bg-sidebar-accent font-medium text-sidebar-accent-foreground"),
    ("sidebar-footer", "flex flex-col gap-2 p-2"),
    ("sidebar-inset", "relative flex w-full flex-1 flex-col bg-background"),
    ("avatar", "relative flex size-8 shrink-0 overflow-hidden rounded-full"),
    ("avatar-fallback", "flex size-full items-center justify-center rounded-full bg-muted text-sm"),
    (
        "empty",
        "flex min-w-0 flex-1 flex-col items-center justify-center gap-6 rounded-lg border border-dashed p-6 text-center \
         md:p-12",
    ),
    ("empty-media", "flex size-10 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground"),
    ("empty-title", "text-lg font-medium"),
    ("empty-description", "text-sm text-muted-foreground whitespace-normal"),
    ("item", "flex flex-wrap items-center gap-4 rounded-md border border-transparent p-4 text-sm transition-colors"),
    ("item-outline", "border-border"),
    ("toaster", "absolute right-4 bottom-4 flex w-[356px] flex-col gap-2 pointer-events-none"),
    (
        "toast",
        "flex w-full items-center gap-1.5 rounded-lg border bg-popover p-4 text-[13px] text-popover-foreground shadow-lg \
         pointer-events-auto",
    ),
    ("calendar", "flex w-fit flex-col gap-4 p-3"),
    ("calendar-weekday", "flex w-8 justify-center text-xs font-normal text-muted-foreground"),
    (
        "calendar-day",
        "flex size-8 items-center justify-center rounded-md p-0 text-sm font-normal outline-none cursor-pointer \
         hover:bg-accent hover:text-accent-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50",
    ),
    ("calendar-day-outside", "text-muted-foreground"),
    ("calendar-day-today", "bg-accent text-accent-foreground"),
    ("calendar-day-selected", "bg-primary text-primary-foreground hover:bg-primary hover:text-primary-foreground"),
    ("table", "relative flex w-full flex-col overflow-x-auto text-sm"),
    ("table-row", "flex w-full items-center border-b transition-colors hover:bg-muted/50"),
    ("table-header-row", "hover:bg-transparent"),
    ("table-footer-row", "border-t border-b-0 bg-muted/50 font-medium"),
    ("table-sort", "flex h-8 w-full items-center gap-2 rounded-md cursor-pointer outline-none transition-all hover:text-muted-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50"),
    ("table-head", "flex h-10 items-center px-2 text-left font-medium whitespace-nowrap text-foreground"),
    ("table-cell", "flex items-center p-2 whitespace-nowrap"),
    ("table-caption", "mt-4 flex justify-center text-sm text-muted-foreground"),
    // (a group of slots is one rounded box, the slots split by lines: a
    // box here has one radius, not a radius a corner)
    (
        "otp-group",
        "flex items-center rounded-md border border-input shadow-xs dark:bg-input/30",
    ),
    ("otp-slot", "relative flex h-[34px] w-9 items-center justify-center border-r border-input text-sm transition-all"),
    ("otp-slot-active", "rounded-sm ring-[3px] ring-ring/50"),
    (
        "input-group",
        "relative flex h-9 w-full min-w-0 items-center rounded-md border border-input shadow-xs transition-all \
         dark:bg-input/30 focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50",
    ),
];

impl Tailwind {
    /// shadcn/ui's look over Tailwind's defaults: the neutral theme's
    /// colours, each switching with the appearance (`bg-background`,
    /// `text-foreground`, `bg-primary`, `text-primary-foreground`,
    /// `secondary`, `muted`, `accent`, `destructive`, `card`, `popover`,
    /// `border`, `input`, `ring`); its radius (`rounded-lg` 10px, `md` 8,
    /// `sm` 6, `xl` 14); borders in `border` and rings in `ring`; and its
    /// components as classes:
    ///
    /// - `button`, with `button-destructive`, `-outline`, `-secondary`,
    ///   `-ghost` or `-link`, and `button-sm`, `-lg` or `-icon`;
    /// - `card` with `card-header`, `-title`, `-description`, `-content`
    ///   and `-footer`; `alert` (`alert-destructive`, `-title`,
    ///   `-description`); `dialog`, `popover`, `tooltip`;
    /// - `input`, `textarea`, `label`; `badge` (`-secondary`,
    ///   `-destructive`, `-outline`); `separator` (`-vertical`), `skeleton`,
    ///   `progress` and `progress-indicator`; `tabs-list`, `tabs-trigger`
    ///   and `tabs-trigger-active`; `page` for the window's background.
    ///
    /// Each is a [component](Self::component): classes after it go over it
    /// (`button w-full`), and the builder can change any of them.
    ///
    /// ```
    /// use threers_ui::prelude::*;
    /// use threers_ui::tailwind::Tailwind;
    ///
    /// let mut ui = Ui::new();
    /// ui.set_global(Tailwind::shadcn());
    /// let root = ui.root();
    /// let card = ui.add_tw(root, "card w-80");
    /// let header = ui.add_tw(card, "card-header");
    /// let title = ui.add_tw(header, "card-title");
    /// ui.add_text(title, "Create project");
    /// let save = ui.add_tw(card, "button mx-6");
    /// ui.add_text(save, "Deploy");
    /// let light = ui.style(save).background;
    /// ui.set_theme(Theme::Dark);
    /// ui.step(1.0); // `transition-all`: the colours move there
    /// assert_ne!(ui.style(save).background, light, "primary switches with the appearance");
    /// ```
    pub fn shadcn() -> Self {
        let mut t = Tailwind::default();
        for (name, light, dark) in COLORS {
            t.colors.insert(
                name.to_owned(),
                Paint::adaptive(parse_color(light), parse_color(dark)),
            );
        }
        // `--radius: 0.625rem`, and Tailwind's radii from it.
        for (name, px) in [("sm", 6.0), ("md", 8.0), ("lg", 10.0), ("xl", 14.0)] {
            t.radii.insert(name.to_owned(), px);
        }
        t.border_color = t.colors["border"];
        t.ring_color = t.colors["ring"].faded(0.5);
        for (name, classes) in COMPONENTS {
            t.components.insert(
                (*name).to_owned(),
                classes.split_whitespace().collect::<Vec<_>>().join(" "),
            );
        }
        t
    }
}

#[cfg(test)]
mod recipes {
    use super::*;

    /// Every recipe reads: a class this UI has no property for would panic
    /// in the component that uses it.
    #[test]
    fn every_recipe_reads() {
        let t = Tailwind::shadcn();
        for (name, _) in COMPONENTS {
            if let Err(e) = t.parse(name) {
                panic!("`{name}`: {e}");
            }
        }
    }
}
