//! UI written as markup, Svelte's way: HTML elements, `{expressions}`,
//! `{#if}` and `{#each}` blocks, `on:` handlers, `bind:` to the state, and
//! `<style>` — read at run time (from a file, a string, a server), rendered
//! by threers-ui into a [`View`], and kept in step with the state as it
//! changes.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::markup::{Markup, Model, Value};
//! use threers_ui::{FixedWidthText, Ui};
//!
//! #[derive(Default)]
//! struct Counter { count: i32, name: String }
//! impl Model for Counter {
//!     threers_ui::model_fields!(count, name);
//!     fn call(&mut self, action: &str, _: &[Value]) {
//!         if action == "reset" { self.count = 0 }
//!     }
//! }
//!
//! let template = Markup::parse(r#"
//!     <h1>Hello {name || "you"}!</h1>
//!     <button on:click={() => count += 1}>Clicked {count} {count == 1 ? "time" : "times"}</button>
//!     {#if count > 2}<p class="note">That's a lot.</p>{/if}
//!     <input bind:value={name} placeholder="Your name">
//!     <style> .note { opacity: 0.6 } </style>
//! "#).unwrap();
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Counter> = Input::new();
//! let mut s = Counter::default();
//! let root = ui.root();
//! let view = template.mount(&mut ui, &mut input, &s, root);
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! let button = ui.query_selector(view.root(), "button").unwrap();
//! for _ in 0..3 {
//!     let r = ui.rect(button);
//!     input.click(&mut ui, &mut s, r.x + 5.0, r.y + 5.0);
//!     ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! }
//! assert_eq!(s.count, 3);
//! assert_eq!(ui.text_content(button), "Clicked 3 times");
//! assert!(ui.query_selector(view.root(), "p.note").is_some());
//! ```
//!
//! # What it reads
//!
//! - **Elements** as HTML has them, each built as a box with a browser's
//!   look for it and its meaning for assistive technology: `div`, `p`,
//!   `span`, `h1`–`h6`, `strong`/`b`, `em`/`i`, `small`, `code`, `a`,
//!   `button`, `ul`/`ol`/`li`, `hr`, `br`, `img`, `section`, `header`,
//!   `footer`, `nav`, `main`, `aside`, `article`, `form`, `label`,
//!   `table`/`thead`/`tbody`/`tr`/`th`/`td`, `progress`; any other tag is a
//!   box with that tag, for its style.
//! - **Controls** bound to the state (`bind:`): `<input bind:value>` (and
//!   `type="password"`, `type="search"`), `<textarea bind:value rows>`,
//!   `<input type="checkbox" bind:checked>`, `<input type="range" min max
//!   step bind:value>`, `<select bind:value>` with `<option value>`s, and
//!   `<Toggle bind:checked label>`. They keep their caret and focus as the
//!   template is rendered again.
//! - **Attributes**: `class` (with `class:name={cond}`), `style` (with
//!   `style:prop={value}`), `id`, `title` (a tooltip), `hidden`,
//!   `disabled`, `role`, `aria-label`, `tabindex`, `placeholder`; any
//!   value can hold `{expressions}`.
//! - **Handlers**: `on:click`, `on:keydown` (with `event.key`), `on:submit`
//!   (Enter in a field): a model action (`{save}`, `{remove(item.id)}`), an
//!   assignment (`{count += 1}`), an arrow (`{() => …}`). See
//!   [`Model`].
//! - **Blocks**: `{#if}…{:else if}…{:else}…{/if}`, `{#each list as item,
//!   i (key)}…{:else}…{/each}` (keyed rows keep their nodes as the list
//!   changes).
//! - **`<style>`**: a [style sheet](crate::stylesheet) over the template.
//! - **Components**: [`Markup::component`] names a template; it is used as
//!   an element (`<Card title="…">…</Card>`), its attributes are its props,
//!   and its `<slot/>` takes what was put inside it. Rust can fill an
//!   element itself ([`Markup::widget`]), and give images by name
//!   ([`Markup::image`]).
//!
//! What it does not: `<script>` (the state and its actions are Rust's),
//! JavaScript beyond expressions, `{@html}`, transitions.

mod expr;
mod parse;
mod value;

pub use value::{FromValue, Model, Value};

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;

use crate::binding::Binding;
use crate::input::Input;
use crate::stylesheet::Stylesheet;
use crate::tree::{NodeId, Ui};
use crate::view::{El, View};
use crate::{Role, Semantics};

use expr::{eval, exec, Expr, Scope, Stmt};
use parse::{Attr, Node, Piece};

/// Where a template could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkupError {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl fmt::Display for MarkupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for MarkupError {}

type Widget<S> = Rc<dyn Fn(&BTreeMap<String, Value>, Vec<El<S>>) -> El<S>>;
type Locals = Vec<(String, Value)>;
/// Writes a value to a bound place.
type Setter<S> = Rc<dyn Fn(&mut S, Value)>;

/// A template, read (see the [module docs](self)).
pub struct Markup<S> {
    nodes: Rc<Vec<Node>>,
    style: String,
    components: HashMap<String, Rc<Vec<Node>>>,
    widgets: HashMap<String, Widget<S>>,
    images: HashMap<String, crate::image::ImageRef>,
    /// What it could not use (an unsupported rule in its style, a
    /// `<script>`).
    pub warnings: Vec<String>,
    /// Each bound control's place in the template, with the names it was
    /// rendered among (an `{#each}` row's item): kept up to date, so a
    /// control that stays where it is writes to where it is now.
    binds: RefCell<HashMap<String, Rc<RefCell<Locals>>>>,
}

impl<S: Model + 'static> Markup<S> {
    /// Reads a template.
    pub fn parse(src: &str) -> Result<Self, MarkupError> {
        let p = parse::parse(src)?;
        let mut warnings = p.warnings;
        if !p.style.trim().is_empty() {
            match Stylesheet::parse(&p.style) {
                Ok(s) => warnings.extend(s.warnings),
                Err(e) => {
                    return Err(MarkupError {
                        line: 0,
                        col: 0,
                        message: format!("in <style>: {e}"),
                    });
                }
            }
        }
        Ok(Markup {
            nodes: Rc::new(parse::tidy_top(p.nodes)),
            style: p.style,
            components: HashMap::new(),
            widgets: HashMap::new(),
            images: HashMap::new(),
            warnings,
            binds: RefCell::default(),
        })
    }

    /// Names a template `name` (capitalised, as `<Card>`) to use as an
    /// element: its attributes are its props, by name; its `<slot/>` holds
    /// what is put inside it. Its `<style>` joins this one's.
    pub fn component(mut self, name: &str, src: &str) -> Result<Self, MarkupError> {
        let p = parse::parse(src).map_err(|e| MarkupError {
            message: format!("in <{name}>: {}", e.message),
            ..e
        })?;
        self.style.push_str(&p.style);
        self.warnings.extend(p.warnings);
        self.components
            .insert(name.to_owned(), Rc::new(parse::tidy_top(p.nodes)));
        Ok(self)
    }

    /// Lets Rust fill the element `name`: `f` gets its attributes' values
    /// and what was put inside it, rendered.
    pub fn widget(
        mut self,
        name: &str,
        f: impl Fn(&BTreeMap<String, Value>, Vec<El<S>>) -> El<S> + 'static,
    ) -> Self {
        self.widgets.insert(name.to_owned(), Rc::new(f));
        self
    }

    /// An image `<img src="name">` shows.
    pub fn image(mut self, name: &str, picture: crate::image::ImageRef) -> Self {
        self.images.insert(name.to_owned(), picture);
        self
    }

    /// Its `<style>`, read.
    pub fn stylesheet(&self) -> Stylesheet {
        Stylesheet::parse(&self.style).unwrap_or_default()
    }

    /// What it describes for `state`, now.
    pub fn render(&self, state: &S) -> Vec<El<S>> {
        let cx = Cx {
            m: self,
            state,
            slot: None,
            path: String::new(),
            list: Default::default(),
        };
        let mut out = vec![];
        cx.nodes(&self.nodes, &[], &mut out);
        out
    }

    /// Builds it under `parent`, with its style sheet, and keeps it in step
    /// with the state after every event and frame.
    pub fn mount(self, ui: &mut Ui, input: &mut Input<S>, state: &S, parent: NodeId) -> Mounted {
        let view = Rc::new(RefCell::new(View::new(
            ui,
            parent,
            "display: flex; flex-direction: column; align-self: stretch; min-width: 0",
        )));
        let root = view.borrow().root();
        ui.set_tag(root, "markup");
        let sheet = self.stylesheet();
        if !sheet.is_empty() {
            ui.add_stylesheet(root, sheet);
        }
        let els = self.render(state);
        view.borrow_mut().update_with(ui, input, state, els);
        let me = Rc::new(self);
        let v = view.clone();
        input.on_after_dispatch(move |input, ui, s| {
            if !ui.contains(root) {
                return false;
            }
            let els = me.render(s);
            v.borrow_mut().update_with(ui, input, s, els);
            true
        });
        Mounted { root }
    }
}

/// A template built in a [`Ui`] (see [`Markup::mount`]).
#[derive(Debug, Clone, Copy)]
pub struct Mounted {
    root: NodeId,
}

impl Mounted {
    /// The box it is built in.
    pub fn root(&self) -> NodeId {
        self.root
    }
}

/// What rendering needs: the template, the state, a component's slot (what
/// was put inside it, and the names there), and where it is (for bound
/// controls' places).
struct Cx<'a, S> {
    m: &'a Markup<S>,
    state: &'a S,
    slot: Option<(&'a [Node], &'a Locals, &'a Cx<'a, S>)>,
    path: String,
    /// Inside a list: whether it is numbered, and how many items so far.
    list: std::cell::Cell<Option<(bool, usize)>>,
}

fn text_of(pieces: &[Piece], scope: &Scope) -> String {
    pieces
        .iter()
        .map(|p| match p {
            Piece::Lit(t) => t.clone(),
            Piece::Expr(e) => eval(e, scope).to_string(),
        })
        .collect()
}

/// A browser's look for an element, as declarations.
fn ua_css(tag: &str) -> &'static str {
    match tag {
        "div" | "section" | "article" | "aside" | "header" | "footer" | "main" | "nav"
        | "form" | "figure" | "fieldset" | "dialog" | "thead" | "tbody" | "tfoot" => {
            "display: flex; flex-direction: column"
        }
        "span" | "label" | "strong" | "b" | "em" | "i" | "small" | "code" | "a" | "mark" | "s"
        | "u" | "sub" | "sup" | "abbr" | "time" | "kbd" => {
            "display: flex; flex-direction: row; align-items: baseline"
        }
        "p" => "display: flex; flex-direction: row; flex-wrap: wrap; align-items: baseline; margin: 0 0 8px 0",
        "h1" => "font-size: 28px; font-weight: bold; margin: 0 0 10px 0",
        "h2" => "font-size: 22px; font-weight: bold; margin: 0 0 8px 0",
        "h3" => "font-size: 18px; font-weight: bold; margin: 0 0 6px 0",
        "h4" => "font-size: 16px; font-weight: bold; margin: 0 0 4px 0",
        "h5" => "font-size: 14px; font-weight: bold; margin: 0 0 4px 0",
        "h6" => "font-size: 13px; font-weight: bold; margin: 0 0 4px 0",
        "button" => {
            "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 6px; \
             padding: 6px 14px; border-radius: 8px; border: 1px solid var(--border); background: var(--raised); \
             cursor: pointer; align-self: flex-start"
        }
        "ul" | "ol" => "display: flex; flex-direction: column; gap: 4px; padding-left: 8px; margin: 0 0 8px 0",
        "li" => "display: flex; flex-direction: row; flex-wrap: wrap; align-items: baseline; gap: 6px",
        "hr" => "height: 1px; align-self: stretch; margin: 8px 0; background: var(--separator)",
        "br" => "flex-basis: 100%; height: 0",
        "table" => "display: flex; flex-direction: column; border: 1px solid var(--border); border-radius: 6px; overflow: hidden",
        "tr" => "display: flex; flex-direction: row; border-bottom: 1px solid var(--separator)",
        "td" => "flex: 1 1 0; min-width: 0; padding: 6px 10px",
        "th" => "flex: 1 1 0; min-width: 0; padding: 6px 10px; font-weight: bold",
        "img" => "flex-shrink: 0",
        _ => "display: flex; flex-direction: column",
    }
}

/// Further looks a tag has: bold, italic, monospace, a link's colour.
fn ua_more(tag: &str) -> &'static str {
    match tag {
        "strong" | "b" => "font-weight: bold",
        "em" | "i" => "font-style: italic",
        "small" => "font-size: 12px",
        "code" | "kbd" => "font-family: monospace; padding: 0 4px; border-radius: 4px; background: var(--separator)",
        "a" => "color: var(--accent-text); cursor: pointer",
        "mark" => "background: #fde68a; color: #111",
        "s" => "text-decoration: line-through",
        "u" => "text-decoration: underline",
        _ => "",
    }
}

/// What an element means, for assistive technology.
fn role_of(tag: &str) -> Option<Role> {
    Some(match tag {
        "h1" => Role::Heading(1),
        "h2" => Role::Heading(2),
        "h3" => Role::Heading(3),
        "h4" => Role::Heading(4),
        "h5" => Role::Heading(5),
        "h6" => Role::Heading(6),
        "button" => Role::Button,
        "a" => Role::Link,
        "ul" | "ol" => Role::List,
        "li" => Role::ListItem,
        "nav" => Role::Navigation,
        "main" => Role::Main,
        "header" => Role::Banner,
        "footer" => Role::ContentInfo,
        "aside" => Role::Complementary,
        "article" => Role::Article,
        "form" => Role::Form,
        "figure" => Role::Figure,
        "img" => Role::Image,
        "hr" => Role::Separator,
        "table" => Role::Table,
        "tr" => Role::Row,
        "td" => Role::Cell,
        "th" => Role::ColumnHeader,
        "dialog" => Role::Dialog,
        "section" => Role::Region,
        _ => return None,
    })
}

/// A `role` attribute's value as a role.
fn aria_role(name: &str) -> Option<Role> {
    use Role::*;
    let all = [
        Generic,
        Group,
        Button,
        Link,
        Checkbox,
        Radio,
        RadioGroup,
        ComboBox,
        ListBox,
        Option,
        Slider,
        TextBox,
        Image,
        List,
        ListItem,
        Dialog,
        Tab,
        TabList,
        TabPanel,
        Toolbar,
        Menu,
        MenuItem,
        Status,
        Alert,
        Region,
        Switch,
        Separator,
        AlertDialog,
        SpinButton,
        ProgressBar,
        SearchBox,
        Navigation,
        Table,
        Row,
        Cell,
        ColumnHeader,
        Tree,
        Grid,
        GridCell,
        TreeGrid,
        RowHeader,
        MenuBar,
        MenuItemCheckbox,
        MenuItemRadio,
        Tooltip,
        Meter,
        ScrollBar,
        Article,
        Figure,
        Log,
        Timer,
        Main,
        Banner,
        Complementary,
        ContentInfo,
        Form,
        Search,
    ];
    if name == "none" || name == "presentation" {
        return Some(Role::None);
    }
    if name == "heading" {
        return Some(Role::Heading(2));
    }
    all.into_iter().find(|r| r.aria() == name)
}

/// `nodes` as HTML lays them out: white space alone between them is a
/// space only in a line of text (beside text or text-level elements); between
/// blocks it is nothing.
fn laid_out(nodes: &[Node]) -> Vec<Node> {
    let blank = |n: &Node| matches!(n, Node::Text(p) if p.iter().all(|p| matches!(p, Piece::Lit(t) if t.trim().is_empty())));
    let flows = nodes.iter().any(|n| match n {
        Node::Text(_) => !blank(n),
        Node::Element { tag, .. } => inline(tag),
        _ => false,
    });
    if flows {
        return nodes.to_vec();
    }
    nodes.iter().filter(|n| !blank(n)).cloned().collect()
}

/// Text-level tags: text beside them flows in a line with them.
fn inline(tag: &str) -> bool {
    matches!(
        tag,
        "span"
            | "strong"
            | "b"
            | "em"
            | "i"
            | "small"
            | "code"
            | "a"
            | "label"
            | "mark"
            | "s"
            | "u"
            | "sub"
            | "sup"
            | "abbr"
            | "time"
            | "kbd"
            | "br"
    )
}

impl<'a, S: Model + 'static> Cx<'a, S> {
    fn scope<'b>(&'b self, locals: &'b [(String, Value)]) -> Scope<'b> {
        Scope {
            locals,
            model: self.state,
        }
    }

    fn nodes(&self, nodes: &[Node], locals: &[(String, Value)], out: &mut Vec<El<S>>) {
        let nodes = &laid_out(nodes)[..];
        // The places of bound controls among these nodes.
        let mut nth = 0usize;
        for n in nodes {
            match n {
                Node::Text(pieces) => {
                    let t = text_of(pieces, &self.scope(locals));
                    if !t.is_empty() {
                        out.push(El::label(t));
                    }
                }
                Node::If { arms, otherwise } => {
                    let scope = self.scope(locals);
                    let body = arms
                        .iter()
                        .find(|(c, _)| eval(c, &scope).truthy())
                        .map_or(&otherwise[..], |(_, b)| &b[..]);
                    self.nodes(body, locals, out);
                }
                Node::Each {
                    list,
                    item,
                    index,
                    key,
                    body,
                    otherwise,
                    id,
                } => {
                    let items = eval(list, &self.scope(locals)).items();
                    if items.is_empty() {
                        self.nodes(otherwise, locals, out);
                    }
                    for (i, v) in items.into_iter().enumerate() {
                        let mut inner: Locals = locals.to_vec();
                        inner.push((item.clone(), v));
                        if let Some(ix) = index {
                            inner.push((ix.clone(), Value::Num(i as f64)));
                        }
                        let k = match key {
                            Some(k) => eval(k, &self.scope(&inner)).to_string(),
                            None => i.to_string(),
                        };
                        let row = Cx {
                            m: self.m,
                            state: self.state,
                            slot: self.slot,
                            path: format!("{}/{id}:{k}", self.path),
                            list: std::cell::Cell::new(self.list.get()),
                        };
                        let mut els = vec![];
                        row.nodes(body, &inner, &mut els);
                        for (j, el) in els.into_iter().enumerate() {
                            out.push(el.key(format!("{id}:{k}:{j}")));
                        }
                    }
                }
                Node::Slot => {
                    if let Some((children, outer, cx)) = self.slot {
                        cx.nodes(children, outer, out);
                    }
                }
                Node::Element {
                    tag,
                    attrs,
                    children,
                } => {
                    nth += 1;
                    if let Some(el) = self.element(tag, attrs, children, locals, nth) {
                        out.push(el);
                    }
                }
            }
        }
    }

    fn element(
        &self,
        tag: &str,
        attrs: &[Attr],
        children: &[Node],
        locals: &[(String, Value)],
        nth: usize,
    ) -> Option<El<S>> {
        let scope = self.scope(locals);
        // The attributes' values.
        let mut values: BTreeMap<String, Value> = BTreeMap::new();
        let mut classes: Vec<String> = vec![];
        let mut styles: Vec<String> = vec![];
        let mut handlers: Vec<(&str, Rc<Stmt>)> = vec![];
        let mut binds: Vec<(&str, &Expr)> = vec![];
        for a in attrs {
            match a {
                Attr::Value(name, None) => {
                    values.insert(name.clone(), Value::Bool(true));
                }
                Attr::Value(name, Some(pieces)) => {
                    let v = match &pieces[..] {
                        [Piece::Expr(e)] => eval(e, &scope),
                        _ => Value::Str(text_of(pieces, &scope)),
                    };
                    if name == "class" {
                        classes.extend(v.to_string().split_whitespace().map(str::to_owned));
                    } else if name == "style" {
                        styles.push(v.to_string());
                    } else {
                        values.insert(name.clone(), v);
                    }
                }
                Attr::Class(name, e) => {
                    if eval(e, &scope).truthy() {
                        classes.push(name.clone());
                    }
                }
                Attr::Style(prop, pieces) => {
                    let v = text_of(pieces, &scope);
                    if !v.is_empty() {
                        styles.push(format!("{prop}: {v}"));
                    }
                }
                Attr::On(event, stmt) => handlers.push((event.as_str(), stmt.clone())),
                Attr::Bind(prop, e) => binds.push((prop.as_str(), e)),
            }
        }
        let attr = |n: &str| values.get(n).cloned().unwrap_or_default();
        if attr("hidden").truthy() && values.contains_key("hidden") {
            return None;
        }
        let path = format!("{}/{nth}", self.path);
        // Components and Rust's own.
        if let Some(body) = self.m.components.get(tag) {
            let props: Locals = values
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .chain([("$slot".to_owned(), Value::Bool(!children.is_empty()))])
                .collect();
            // (the slot's names: the caller's, kept alive for the call)
            let outer: Locals = locals.to_vec();
            let inner = Cx {
                m: self.m,
                state: self.state,
                slot: Some((children, &outer, self)),
                path: path.clone(),
                list: Default::default(),
            };
            let mut els = vec![];
            inner.nodes(body, &props, &mut els);
            let el = El::div("display: flex; flex-direction: column")
                .tag(tag.to_lowercase())
                .class(classes.join(" "))
                .children(els);
            return Some(self.finish(el, tag, &values, &styles, handlers, locals));
        }
        if let Some(w) = self.m.widgets.get(tag) {
            let mut kids = vec![];
            self.nodes(children, locals, &mut kids);
            let el = w(&values, kids);
            return Some(self.finish(el, tag, &values, &styles, handlers, locals));
        }
        // Controls bound to the state.
        if let Some(el) = self.control(tag, &values, &binds, children, locals, &path) {
            let el = el.tag(tag).class(classes.join(" "));
            return Some(self.finish(el, tag, &values, &styles, handlers, locals));
        }
        // Any other element: a box. A list counts its items as they come.
        let outer_list = self.list.get();
        if tag == "ul" || tag == "ol" {
            self.list.set(Some((tag == "ol", 0)));
        }
        let marker = (tag == "li")
            .then_some(outer_list)
            .flatten()
            .map(|(numbered, n)| {
                self.list.set(Some((numbered, n + 1)));
                numbered.then(|| n + 1)
            });
        let inner_list = if tag == "li" { None } else { self.list.get() };
        if tag == "li" {
            self.list.set(None);
        }
        let mut kids = vec![];
        self.nodes(children, locals, &mut kids);
        match tag {
            "ul" | "ol" => self.list.set(outer_list),
            "li" => self.list.set(outer_list.map(|(o, n)| (o, n + 1))),
            _ => self.list.set(inner_list.or(outer_list)),
        }
        // Its marker: drawn, not read (as `::marker`).
        if let Some(m) = marker {
            let mark = match m {
                Some(n) => El::div("opacity: 0.7").child(El::label(format!("{n}."))),
                None => El::div("width: 5px; height: 5px; border-radius: 3px; background: var(--text); opacity: 0.6; align-self: center; flex-shrink: 0"),
            };
            kids.insert(0, mark.semantics(Semantics::new(Role::Generic).hidden()));
        }
        let mut css = format!("{}; {}", ua_css(tag), ua_more(tag));
        // Text with text-level elements beside it flows in a line.
        let has_text = children.iter().any(|c| matches!(c, Node::Text(_)));
        let has_inline = children
            .iter()
            .any(|c| matches!(c, Node::Element { tag, .. } if inline(tag)));
        if has_text && has_inline && !inline(tag) {
            css.push_str("; flex-direction: row; flex-wrap: wrap; align-items: baseline");
        }
        if tag == "img" {
            let (w, h) = (attr("width"), attr("height"));
            if w != Value::Null {
                css.push_str(&format!("; width: {}px", w.num()));
            }
            if h != Value::Null {
                css.push_str(&format!("; height: {}px", h.num()));
            }
            if let Some(picture) = self.m.images.get(&attr("src").to_string()) {
                let el =
                    crate::view::image(format!("{path}:{}", attr("src")), picture.clone(), &css);
                return Some(self.finish(
                    el.tag(tag).class(classes.join(" ")),
                    tag,
                    &values,
                    &styles,
                    handlers,
                    locals,
                ));
            }
        }
        if tag == "progress" {
            let max = if values.contains_key("max") {
                attr("max").num()
            } else {
                1.0
            };
            let v = values
                .get("value")
                .map(|v| (v.num() / max.max(1e-9)) as f32);
            let el = crate::view::progress_view(v);
            return Some(self.finish(
                el.tag(tag).class(classes.join(" ")),
                tag,
                &values,
                &styles,
                handlers,
                locals,
            ));
        }
        let el = El::div(&css)
            .tag(tag)
            .class(classes.join(" "))
            .children(kids);
        Some(self.finish(el, tag, &values, &styles, handlers, locals))
    }

    /// What every element takes: its id, inline style, meaning, tooltip,
    /// handlers.
    fn finish(
        &self,
        mut el: El<S>,
        tag: &str,
        values: &BTreeMap<String, Value>,
        styles: &[String],
        handlers: Vec<(&str, Rc<Stmt>)>,
        locals: &[(String, Value)],
    ) -> El<S> {
        let attr = |n: &str| values.get(n).cloned();
        if let Some(id) = attr("id") {
            el = el.id(id.to_string());
        }
        if !styles.is_empty() {
            el = el.css(&styles.join("; "));
        }
        // Its meaning: the tag's, a `role` given, a name given; something
        // pressed is a button, so the keyboard reaches it too.
        let mut role = attr("role")
            .and_then(|r| aria_role(&r.to_string()))
            .or_else(|| role_of(tag));
        let clicks = handlers.iter().any(|(e, _)| *e == "click");
        if clicks && role.is_none() {
            role = Some(Role::Button);
        }
        if let Some(r) = role {
            let mut s = Semantics::new(r);
            if let Some(l) =
                attr("aria-label").or_else(|| (tag == "img").then(|| attr("alt")).flatten())
            {
                s = s.label(l.to_string());
            }
            if let Some(t) = attr("tabindex") {
                s = s.tab_index(t.num() as i32);
            }
            if attr("aria-current").is_some_and(|v| v.truthy()) {
                s.current = true;
            }
            el = el.semantics(s);
        }
        if let Some(t) = attr("title") {
            el = el.help(t.to_string());
        }
        if tag == "button" || tag == "a" || clicks {
            el = el.hover("background: var(--hover)");
        }
        for (event, stmt) in handlers {
            let locals: Locals = locals.to_vec();
            match event {
                "click" => {
                    el = el.on_click(move |s: &mut S, _| run(&stmt, s, &locals));
                }
                "keydown" => {
                    el = el.on_key(move |s: &mut S, _, key, _, _| {
                        let mut l = locals.clone();
                        l.push(("event".into(), Value::map([("key", Value::from(key))])));
                        run(&stmt, s, &l);
                        true
                    });
                }
                "submit" => {
                    el = el.on_submit(move |s: &mut S| run(&stmt, s, &locals));
                }
                other => crate::mistake::report(format_args!(
                    "markup: `on:{other}` is not an event it has"
                )),
            }
        }
        if attr("disabled").is_some_and(|v| v.truthy()) {
            el = el.disabled(true);
        }
        el
    }

    /// A control bound to the state, for the tags that are controls.
    fn control(
        &self,
        tag: &str,
        values: &BTreeMap<String, Value>,
        binds: &[(&str, &Expr)],
        children: &[Node],
        locals: &[(String, Value)],
        path: &str,
    ) -> Option<El<S>> {
        let attr = |n: &str| values.get(n).cloned().unwrap_or_default();
        let bound = |prop: &str| {
            binds
                .iter()
                .find(|(p, _)| *p == prop)
                .map(|(_, e)| (*e).clone())
        };
        // The names it was rendered among, kept up to date for its place.
        let cell = {
            let mut b = self.m.binds.borrow_mut();
            let c = b
                .entry(path.to_owned())
                .or_insert_with(|| Rc::new(RefCell::new(vec![])))
                .clone();
            *c.borrow_mut() = locals.to_vec();
            c
        };
        let label = [attr("aria-label"), attr("placeholder"), attr("name")]
            .into_iter()
            .find(|v| v.truthy())
            .map(|v| v.to_string())
            .unwrap_or_default();
        let kind = attr("type").to_string();
        match (tag, kind.as_str()) {
            ("input", "checkbox") => {
                let e = bound("checked")?;
                let on = eval(&e, &self.scope(locals)).truthy();
                let set = setter(e, cell);
                // An `aria-label` names it without showing (the text beside it
                // in the template is what shows).
                let named = values.contains_key("aria-label");
                let el = crate::view::checkbox(
                    if named { String::new() } else { label.clone() },
                    on,
                    move |s: &mut S, v| set(s, Value::Bool(v)),
                );
                Some(if named {
                    el.accessibility_label(label)
                } else {
                    el
                })
            }
            ("Toggle", _) => {
                let e = bound("checked")?;
                let on = eval(&e, &self.scope(locals)).truthy();
                let set = setter(e, cell);
                Some(crate::view::toggle(
                    attr("label").to_string(),
                    on,
                    move |s: &mut S, v| set(s, Value::Bool(v)),
                ))
            }
            ("input", "range") => {
                let e = bound("value")?;
                let min = if values.contains_key("min") {
                    attr("min").num() as f32
                } else {
                    0.0
                };
                let max = if values.contains_key("max") {
                    attr("max").num() as f32
                } else {
                    100.0
                };
                let step = if values.contains_key("step") {
                    attr("step").num() as f32
                } else {
                    1.0
                };
                let b = binding(e, cell).map(|v| v.num() as f32, |f: f32| Value::Num(f as f64));
                Some(crate::view::slider(label, b, min..=max, step).key(format!("bind{path}")))
            }
            ("input", t) => {
                let e = bound("value")?;
                let b = binding(e, cell).map(|v| v.to_string(), Value::Str);
                let el = match t {
                    "password" => crate::view::password_field(label, ("Show", "Hide"), b),
                    "search" => crate::view::search_field(label, b),
                    _ => crate::view::text_field(label, b),
                };
                Some(el.key(format!("bind{path}")))
            }
            ("textarea", _) => {
                let e = bound("value")?;
                let rows = if values.contains_key("rows") {
                    attr("rows").num() as u32
                } else {
                    3
                };
                let b = binding(e, cell).map(|v| v.to_string(), Value::Str);
                Some(crate::view::text_editor(label, b, rows).key(format!("bind{path}")))
            }
            ("select", _) => {
                let e = bound("value")?;
                // Its options: each a value and what it says.
                let mut options: Vec<(Value, String)> = vec![];
                collect_options(self, children, locals, &mut options);
                let now = eval(&e, &self.scope(locals));
                let selected = options
                    .iter()
                    .position(|(v, _)| *v == now || v.to_string() == now.to_string());
                let labels: Vec<String> = options.iter().map(|o| o.1.clone()).collect();
                let set = setter(e, cell);
                Some(crate::view::picker_menu(
                    label,
                    labels,
                    selected,
                    move |s: &mut S, i| {
                        if let Some((v, _)) = options.get(i) {
                            set(s, v.clone());
                        }
                    },
                ))
            }
            _ => None,
        }
    }
}

/// The `<option>`s of a `<select>` (inside `{#each}`s and `{#if}`s too).
fn collect_options<S: Model + 'static>(
    cx: &Cx<S>,
    nodes: &[Node],
    locals: &[(String, Value)],
    out: &mut Vec<(Value, String)>,
) {
    for n in nodes {
        match n {
            Node::Element {
                tag,
                attrs,
                children,
            } if tag == "option" => {
                let scope = cx.scope(locals);
                let said: String = children
                    .iter()
                    .filter_map(|c| match c {
                        Node::Text(p) => Some(text_of(p, &scope)),
                        _ => None,
                    })
                    .collect();
                let value = attrs
                    .iter()
                    .find_map(|a| match a {
                        Attr::Value(n, Some(p)) if n == "value" => Some(match &p[..] {
                            [Piece::Expr(e)] => eval(e, &scope),
                            _ => Value::Str(text_of(p, &scope)),
                        }),
                        _ => None,
                    })
                    .unwrap_or_else(|| Value::Str(said.clone()));
                out.push((value, said.trim().to_owned()));
            }
            Node::Each {
                list,
                item,
                index,
                body,
                ..
            } => {
                for (i, v) in eval(list, &cx.scope(locals))
                    .items()
                    .into_iter()
                    .enumerate()
                {
                    let mut inner = locals.to_vec();
                    inner.push((item.clone(), v));
                    if let Some(ix) = index {
                        inner.push((ix.clone(), Value::Num(i as f64)));
                    }
                    collect_options(cx, body, &inner, out);
                }
            }
            Node::If { arms, otherwise } => {
                let scope = cx.scope(locals);
                let body = arms
                    .iter()
                    .find(|(c, _)| eval(c, &scope).truthy())
                    .map_or(&otherwise[..], |(_, b)| &b[..]);
                collect_options(cx, body, locals, out);
            }
            _ => {}
        }
    }
}

/// Runs a handler, saying what went wrong if it could not.
fn run<S: Model>(stmt: &Stmt, s: &mut S, locals: &[(String, Value)]) {
    if let Err(e) = exec(stmt, s, locals) {
        crate::mistake::report(format_args!("markup: {e}"));
    }
}

/// Writes a bound place, with the names it is now among.
fn setter<S: Model + 'static>(e: Expr, cell: Rc<RefCell<Locals>>) -> Setter<S> {
    Rc::new(move |s: &mut S, v: Value| {
        let stmt = Stmt::Assign(e.clone(), None, Expr::Lit(v));
        let locals = cell.borrow().clone();
        run(&stmt, s, &locals);
    })
}

/// A binding to a place in the state (`bind:value={item.title}`), read and
/// written with the names it is now among.
fn binding<S: Model + 'static>(e: Expr, cell: Rc<RefCell<Locals>>) -> Binding<S, Value> {
    let (read, c2) = (e.clone(), cell.clone());
    let set = setter(e, cell);
    Binding::new(
        move |s: &S| {
            let locals = c2.borrow().clone();
            eval(
                &read,
                &Scope {
                    locals: &locals,
                    model: s,
                },
            )
        },
        move |s: &mut S, v| set(s, v),
    )
}
