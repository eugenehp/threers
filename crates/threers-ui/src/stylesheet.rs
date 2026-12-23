//! Style sheets: CSS rules that style nodes by what they are — a tag, an
//! id, classes — and where they are, as a page's `<style>` does.
//!
//! ```
//! use threers_ui::stylesheet::Stylesheet;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let sheet = Stylesheet::parse("
//!     .card { padding: 12px; background: #222 }
//!     .card > .title { font-weight: bold }
//!     .card:hover { background: #333 }
//!     @media (max-width: 600px) { .card { padding: 4px } }
//! ").unwrap();
//! ui.add_stylesheet(root, sheet);
//! let card = ui.add_box(root, style! {});
//! ui.set_classes(card, "card");
//! ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
//! assert_eq!(ui.style(card).padding.left, 12.0);
//! ui.layout(500.0, 600.0, &mut FixedWidthText(7.0));
//! assert_eq!(ui.style(card).padding.left, 4.0, "narrow: the media rule");
//! ```
//!
//! What it supports:
//!
//! - **Selectors**: a tag (`button`, see [`Ui::set_tag`]), `#id`
//!   ([`Ui::set_element_id`]), `.class` ([`Ui::set_classes`]), `*`; any of
//!   them together; descendant (` `), child (`>`), next (`+`) and later
//!   (`~`) siblings; lists (`a, b`); `:not(…)` of one compound.
//! - **Pseudo-classes**: `:hover`, `:active`, `:focus`, `:focus-visible`,
//!   `:focus-within` and `:disabled` follow the node's state as it changes
//!   (on an ancestor too, for one of them: `.card:hover .title`);
//!   `:first-child`, `:last-child`, `:only-child`, `:nth-child(an+b)`
//!   (`odd`, `even`), `:empty`, `:root` go by its place.
//! - **`@media`**: `min-width`, `max-width` (followed as the window
//!   changes), `prefers-color-scheme` (followed as the appearance changes),
//!   `prefers-reduced-motion` and `orientation` (as they are when the sheet
//!   is applied); `and`, lists, `screen`, `all`, `not all`.
//! - **`@container`**: `min-width` and `max-width` of the nearest box with
//!   `container-type` (or `container-name` matching the one named), followed
//!   as it is laid out.
//!
//! Rules go over the style a node was built with (its `style!`), in the
//! order of their specificity and then of the sheet; a node's own
//! declarations ([`Ui::set_inline_style`], a `style` attribute) go over
//! them; state styles given in code (`hover_style`…) go over all of it.
//! Nodes added later are styled at the next layout. Declarations a node's
//! style cannot take are dropped, and listed in [`Stylesheet::warnings`].

use std::rc::Rc;

use crate::states::{Declarations, GroupState, When};
use crate::tree::{NodeId, Ui};

/// A rule that matched: its specificity, sheet, place, conditions and
/// declarations.
type Matched = ((u32, u32, u32), usize, usize, When, Declarations);

/// What a node is to a style sheet: its tag, id, and declarations of its
/// own that go over the sheet's (its classes are kept with
/// [`patch`](crate::patch)'s).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ident {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub inline: Vec<(String, String)>,
}

/// A parsed style sheet.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    rules: Vec<Rule>,
    /// What was read but cannot be used: unknown at-rules, selectors and
    /// declarations, each with why.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct Rule {
    selector: Complex,
    decls: Declarations,
    media: Media,
    container: Option<ContainerCond>,
    specificity: (u32, u32, u32),
    order: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    Next,
    Later,
}

/// Compounds from the left, each with how it joins the next.
#[derive(Debug, Clone, Default)]
struct Complex {
    parts: Vec<(Compound, Option<Combinator>)>,
}

#[derive(Debug, Clone, Default)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    pseudo: Vec<Pseudo>,
    not: Vec<Compound>,
}

#[derive(Debug, Clone, PartialEq)]
enum Pseudo {
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Disabled,
    FirstChild,
    LastChild,
    OnlyChild,
    /// `an + b`, from 1.
    NthChild(i32, i32),
    Empty,
    Root,
}

impl Pseudo {
    fn is_state(&self) -> bool {
        matches!(
            self,
            Pseudo::Hover
                | Pseudo::Active
                | Pseudo::Focus
                | Pseudo::FocusVisible
                | Pseudo::FocusWithin
                | Pseudo::Disabled
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Media {
    min_width: Option<f32>,
    max_width: Option<f32>,
    dark: Option<bool>,
    reduce_motion: Option<bool>,
    portrait: Option<bool>,
    never: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ContainerCond {
    name: Option<String>,
    min: Option<f32>,
    max: Option<f32>,
}

impl Stylesheet {
    /// Reads CSS text. Fails only where it cannot be read at all (a brace
    /// left open); what it cannot use is left out and said in
    /// [`warnings`](Self::warnings).
    pub fn parse(css: &str) -> Result<Stylesheet, String> {
        let text = strip_comments(css);
        let mut sheet = Stylesheet::default();
        let mut order = 0;
        parse_block(&text, &Media::default(), None, &mut sheet, &mut order)?;
        Ok(sheet)
    }

    /// How many rules it has (a rule of a selector list counts once a
    /// selector).
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = match rest[i + 2..].find("*/") {
            Some(j) => &rest[i + 2 + j + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The text up to the brace closing the one before `from`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_block(
    text: &str,
    media: &Media,
    container: Option<&ContainerCond>,
    sheet: &mut Stylesheet,
    order: &mut usize,
) -> Result<(), String> {
    let mut rest = text.trim();
    while !rest.is_empty() {
        let open = rest
            .find('{')
            .ok_or_else(|| format!("expected `{{` after `{}`", rest.trim()))?;
        let close = matching_brace(rest, open).ok_or("a `{` is never closed")?;
        let head = rest[..open].trim();
        let body = &rest[open + 1..close];
        rest = rest[close + 1..].trim_start();
        if let Some(q) = head.strip_prefix("@media") {
            // A list of queries: a rule for each that can hold.
            for one in q.split(',') {
                let m = parse_media(one.trim(), media, &mut sheet.warnings);
                parse_block(body, &m, container, sheet, order)?;
            }
        } else if let Some(q) = head.strip_prefix("@container") {
            let c = parse_container(q.trim(), &mut sheet.warnings);
            parse_block(body, media, c.as_ref(), sheet, order)?;
        } else if head.starts_with('@') {
            sheet.warnings.push(format!("`{head}` is not supported"));
        } else {
            let decls = parse_declarations(body, &mut sheet.warnings);
            for sel in head.split(',') {
                match parse_selector(sel.trim()) {
                    Some(selector) => {
                        let specificity = specificity(&selector);
                        sheet.rules.push(Rule {
                            selector,
                            decls: decls.clone(),
                            media: media.clone(),
                            container: container.cloned(),
                            specificity,
                            order: *order,
                        });
                        *order += 1;
                    }
                    None => sheet
                        .warnings
                        .push(format!("the selector `{}` is not supported", sel.trim())),
                }
            }
        }
    }
    Ok(())
}

/// `name: value;` declarations, those a style can take.
pub(crate) fn parse_declarations(body: &str, warnings: &mut Vec<String>) -> Declarations {
    let mut out = vec![];
    for d in split_top(body, ';') {
        let d = d.trim();
        if d.is_empty() {
            continue;
        }
        let Some((name, value)) = d.split_once(':') else {
            warnings.push(format!("`{d}` is not a declaration"));
            continue;
        };
        let name = name.trim().to_lowercase();
        let value = value.trim().trim_end_matches("!important").trim();
        // Kept only if a style takes it (the 3D ones go to the transform).
        let mut scratch = crate::Style::default();
        let takes = crate::depth::is_property(&name)
            || value.contains("var(")
            || crate::css::try_apply(&mut scratch, &name, value);
        if takes {
            out.push((name, value.to_owned()));
        } else {
            warnings.push(format!("`{name}: {value}` is not supported"));
        }
    }
    out
}

/// `text` split at `sep`, not inside parentheses or quotes.
fn split_top(text: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    let mut out = vec![];
    for (i, c) in text.char_indices() {
        match c {
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            '(' if quote.is_none() => depth += 1,
            ')' if quote.is_none() => depth -= 1,
            c if c == sep && depth == 0 && quote.is_none() => {
                out.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out
}

fn parse_media(q: &str, outer: &Media, warnings: &mut Vec<String>) -> Media {
    let mut m = outer.clone();
    let q = q.trim();
    if q.starts_with("not ") || q == "print" || q.starts_with("print ") {
        m.never = true;
        return m;
    }
    for part in q.split(" and ") {
        let part = part.trim();
        if matches!(part, "" | "screen" | "all" | "only screen") {
            continue;
        }
        let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) else {
            warnings.push(format!("the media query `{part}` is not supported"));
            m.never = true;
            continue;
        };
        let (k, v) = match inner.split_once(':') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (inner.trim(), ""),
        };
        match k {
            "min-width" => m.min_width = crate::css::px(v),
            // CSS's `max-width` takes the width itself.
            "max-width" => m.max_width = crate::css::px(v).map(|w| w + 0.001),
            "prefers-color-scheme" => m.dark = Some(v == "dark"),
            "prefers-reduced-motion" => m.reduce_motion = Some(v == "reduce"),
            "orientation" => m.portrait = Some(v == "portrait"),
            _ => {
                warnings.push(format!("the media feature `{k}` is not supported"));
                m.never = true;
            }
        }
    }
    m
}

fn parse_container(q: &str, warnings: &mut Vec<String>) -> Option<ContainerCond> {
    let (name, cond) = match q.find('(') {
        Some(0) => (None, q),
        Some(i) => (Some(q[..i].trim().to_owned()), &q[i..]),
        None => {
            warnings.push(format!("the container query `{q}` is not supported"));
            return None;
        }
    };
    let mut c = ContainerCond {
        name: name.filter(|n| !n.is_empty()),
        min: None,
        max: None,
    };
    for part in cond.split(" and ") {
        let inner = part.trim().trim_start_matches('(').trim_end_matches(')');
        let (k, v) = inner.split_once(':')?;
        match k.trim() {
            "min-width" | "min-inline-size" => c.min = crate::css::px(v.trim()),
            "max-width" | "max-inline-size" => c.max = crate::css::px(v.trim()).map(|w| w + 0.001),
            other => {
                warnings.push(format!("the container feature `{other}` is not supported"));
                return None;
            }
        }
    }
    Some(c)
}

fn parse_selector(sel: &str) -> Option<Complex> {
    if sel.is_empty() {
        return None;
    }
    // Combinators as words of their own.
    let spaced = sel
        .replace('>', " > ")
        .replace('+', " + ")
        .replace('~', " ~ ");
    let mut parts: Vec<(Compound, Option<Combinator>)> = vec![];
    let mut pending: Option<Combinator> = None;
    for w in spaced.split_whitespace() {
        let comb = match w {
            ">" => Some(Combinator::Child),
            "+" => Some(Combinator::Next),
            "~" => Some(Combinator::Later),
            _ => None,
        };
        if let Some(c) = comb {
            pending = Some(c);
            continue;
        }
        let compound = parse_compound(w)?;
        if let Some(last) = parts.last_mut() {
            last.1 = Some(pending.take().unwrap_or(Combinator::Descendant));
        } else if pending.is_some() {
            return None;
        }
        parts.push((compound, None));
    }
    (!parts.is_empty() && pending.is_none()).then_some(Complex { parts })
}

fn parse_compound(w: &str) -> Option<Compound> {
    let mut c = Compound::default();
    let chars: Vec<char> = w.chars().collect();
    let mut i = 0;
    let name = |i: &mut usize| -> String {
        let start = *i;
        while *i < chars.len()
            && (chars[*i].is_alphanumeric() || chars[*i] == '-' || chars[*i] == '_')
        {
            *i += 1;
        }
        chars[start..*i].iter().collect()
    };
    if i < chars.len() && chars[i] == '*' {
        i += 1;
    } else if i < chars.len() && chars[i].is_alphabetic() {
        c.tag = Some(name(&mut i).to_lowercase());
    }
    while i < chars.len() {
        match chars[i] {
            '.' => {
                i += 1;
                c.classes.push(name(&mut i));
            }
            '#' => {
                i += 1;
                c.id = Some(name(&mut i));
            }
            ':' => {
                i += 1;
                if i < chars.len() && chars[i] == ':' {
                    // pseudo-elements: none
                    return None;
                }
                let n = name(&mut i);
                let arg = if i < chars.len() && chars[i] == '(' {
                    let start = i + 1;
                    let mut depth = 0;
                    while i < chars.len() {
                        match chars[i] {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                    let a: String = chars[start..i.min(chars.len())].iter().collect();
                    i += 1;
                    Some(a)
                } else {
                    None
                };
                match (n.as_str(), arg) {
                    ("hover", None) => c.pseudo.push(Pseudo::Hover),
                    ("active", None) => c.pseudo.push(Pseudo::Active),
                    ("focus", None) => c.pseudo.push(Pseudo::Focus),
                    ("focus-visible", None) => c.pseudo.push(Pseudo::FocusVisible),
                    ("focus-within", None) => c.pseudo.push(Pseudo::FocusWithin),
                    ("disabled", None) => c.pseudo.push(Pseudo::Disabled),
                    ("first-child", None) => c.pseudo.push(Pseudo::FirstChild),
                    ("last-child", None) => c.pseudo.push(Pseudo::LastChild),
                    ("only-child", None) => c.pseudo.push(Pseudo::OnlyChild),
                    ("empty", None) => c.pseudo.push(Pseudo::Empty),
                    ("root", None) => c.pseudo.push(Pseudo::Root),
                    ("nth-child", Some(a)) => {
                        let (a, b) = nth(&a)?;
                        c.pseudo.push(Pseudo::NthChild(a, b));
                    }
                    ("not", Some(a)) => {
                        let inner = parse_compound(a.trim())?;
                        // only structure inside `:not`
                        if inner.pseudo.iter().any(Pseudo::is_state) {
                            return None;
                        }
                        c.not.push(inner);
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    Some(c)
}

/// `an+b` as `(a, b)`: `odd`, `even`, `3`, `2n+1`, `-n+3`.
fn nth(v: &str) -> Option<(i32, i32)> {
    let v: String = v.chars().filter(|c| !c.is_whitespace()).collect();
    match v.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match v.split_once('n') {
        None => Some((0, v.parse().ok()?)),
        Some((a, b)) => {
            let a = match a {
                "" | "+" => 1,
                "-" => -1,
                a => a.parse().ok()?,
            };
            let b = if b.is_empty() { 0 } else { b.parse().ok()? };
            Some((a, b))
        }
    }
}

fn specificity(c: &Complex) -> (u32, u32, u32) {
    let mut s = (0, 0, 0);
    fn add(c: &Compound, s: &mut (u32, u32, u32)) {
        s.0 += c.id.is_some() as u32;
        s.1 += c.classes.len() as u32 + c.pseudo.len() as u32;
        s.2 += c.tag.is_some() as u32;
        for n in &c.not {
            add(n, s);
        }
    }
    for (p, _) in &c.parts {
        add(p, &mut s);
    }
    s
}

impl Ui {
    /// Styles `scope` and everything inside it by `sheet` (see the
    /// [module docs](self)), from the next layout on. Several sheets
    /// cascade in the order they are added.
    pub fn add_stylesheet(&mut self, scope: NodeId, sheet: Stylesheet) {
        self.env.sheets.push((scope, Rc::new(sheet)));
        self.env.sheets_dirty = true;
        self.touch(scope);
    }

    /// Takes away the sheets on `scope`; what they styled goes back to its
    /// own style at the next layout.
    pub fn remove_stylesheets(&mut self, scope: NodeId) {
        self.env.sheets.retain(|(s, _)| *s != scope);
        self.env.sheets_dirty = true;
        self.touch(scope);
    }

    fn ident_mut(&mut self, node: NodeId) -> &mut Ident {
        self.env.sheets_dirty = true;
        self.touch(node);
        self.node_mut(node)
            .ident
            .get_or_insert_with(Default::default)
    }

    fn ident(&self, node: NodeId) -> Option<&Ident> {
        self.node(node).ident.as_deref()
    }

    /// Names what kind of thing `node` is for style sheets' type selectors
    /// (`button`, `li`): markup gives each element its tag.
    pub fn set_tag(&mut self, node: NodeId, tag: &str) {
        self.ident_mut(node).tag = Some(tag.to_lowercase());
    }

    pub fn tag(&self, node: NodeId) -> Option<&str> {
        self.ident(node)?.tag.as_deref()
    }

    /// Gives `node` an id for `#id` selectors and [`find_element`](Self::find_element).
    pub fn set_element_id(&mut self, node: NodeId, id: &str) {
        self.ident_mut(node).id = Some(id.to_owned());
    }

    pub fn element_id(&self, node: NodeId) -> Option<&str> {
        self.ident(node)?.id.as_deref()
    }

    /// The node under `scope` (itself included) with id `id`.
    pub fn find_element(&self, scope: NodeId, id: &str) -> Option<NodeId> {
        self.subtree(scope)
            .into_iter()
            .find(|&n| self.element_id(n) == Some(id))
    }

    /// Sets `node`'s classes from a list by spaces (`"card selected"`):
    /// the same classes as [`add_class`](Self::add_class)'s, which a
    /// [defined](Self::define_class) class styles too.
    pub fn set_classes(&mut self, node: NodeId, classes: &str) {
        let want: Vec<&str> = classes.split_whitespace().collect();
        for c in self.classes(node).to_vec() {
            if !want.contains(&c.as_str()) {
                self.remove_class(node, &c);
            }
        }
        for c in want {
            if !self.has_class(node, c) {
                self.add_class(node, c);
            }
        }
    }

    /// `node`'s classes, in the order they were given.
    pub fn classes(&self, node: NodeId) -> &[String] {
        self.env.classes.nodes.get(&node).map_or(&[], |(_, c)| c)
    }

    /// Puts `class` on `node` (`on`) or takes it off.
    pub fn toggle_class(&mut self, node: NodeId, class: &str, on: bool) {
        match (self.has_class(node, class), on) {
            (false, true) => self.add_class(node, class),
            (true, false) => self.remove_class(node, class),
            _ => {}
        }
    }

    /// Declarations of `node`'s own that go over style sheets' (a `style`
    /// attribute), applied now and kept over the sheets as they change.
    pub fn set_inline_style(&mut self, node: NodeId, css: &str) {
        let mut warnings = vec![];
        let d = parse_declarations(css, &mut warnings);
        for w in warnings {
            crate::mistake::report(format_args!("set_inline_style: {w}"));
        }
        self.ident_mut(node).inline = d;
        self.env.sheets_fresh.push(node);
    }

    /// The first node under `scope` (itself included), in tree order, that
    /// `selector` matches, by its structure (state pseudo-classes are
    /// taken to hold).
    pub fn query_selector(&self, scope: NodeId, selector: &str) -> Option<NodeId> {
        self.query_selector_all(scope, selector).into_iter().next()
    }

    /// Every node under `scope` (itself included), in tree order, that
    /// `selector` matches (see [`query_selector`](Self::query_selector)).
    pub fn query_selector_all(&self, scope: NodeId, selector: &str) -> Vec<NodeId> {
        let list: Vec<Complex> = split_top(selector, ',')
            .into_iter()
            .filter_map(|s| parse_selector(s.trim()))
            .collect();
        self.subtree(scope)
            .into_iter()
            .filter(|&n| list.iter().any(|c| self.match_complex(n, c).is_some()))
            .collect()
    }

    /// `scope` and everything under it, in tree order.
    pub(crate) fn subtree(&self, scope: NodeId) -> Vec<NodeId> {
        let mut out = vec![];
        let mut stack = vec![scope];
        while let Some(n) = stack.pop() {
            if !self.contains(n) {
                continue;
            }
            out.push(n);
            stack.extend(self.children(n).iter().rev().copied());
        }
        out
    }

    /// Restyles by the sheets what changed since they were last applied.
    pub(crate) fn apply_stylesheets(&mut self) {
        let fresh = std::mem::take(&mut self.env.sheets_fresh);
        let all = std::mem::take(&mut self.env.sheets_dirty);
        if !all && fresh.is_empty() {
            return;
        }
        let mut targets: Vec<NodeId> = vec![];
        if all {
            // Every node a sheet reaches, and every node one styled before.
            for (scope, _) in &self.env.sheets {
                targets.extend(self.subtree(*scope));
            }
            for i in 0..self.nodes.len() {
                if !self.nodes[i].removed
                    && self.nodes[i]
                        .states
                        .as_ref()
                        .is_some_and(|s| !s.sheet.is_empty())
                {
                    targets.push(self.id_at(i));
                }
            }
        } else {
            for f in fresh.into_iter().filter(|&f| self.contains(f)) {
                // Its siblings too: their place among them changed.
                if let Some(p) = self.parent(f) {
                    targets.extend(self.children(p).to_vec());
                }
                targets.extend(self.subtree(f));
            }
        }
        targets.sort_by_key(|n| n.0);
        targets.dedup();
        let sheets = self.env.sheets.clone();
        for n in targets {
            self.style_by_sheets(n, &sheets);
        }
    }

    fn style_by_sheets(&mut self, node: NodeId, sheets: &[(NodeId, Rc<Stylesheet>)]) {
        if !self.contains(node) {
            return;
        }
        // (specificity, sheet, place in it, conditions, declarations)
        let mut matched: Vec<Matched> = vec![];
        for (k, (scope, sheet)) in sheets.iter().enumerate() {
            if !(node == *scope || self.ancestors(node).any(|a| a == *scope)) {
                continue;
            }
            for r in &sheet.rules {
                if !self.media_static(&r.media) {
                    continue;
                }
                let Some(mut when) = self.match_complex(node, &r.selector) else {
                    continue;
                };
                if when.group.is_some() {
                    self.name_group(node, &r.selector);
                }
                when.min_width = r.media.min_width;
                when.max_width = r.media.max_width;
                if let Some(d) = r.media.dark {
                    when.appearance = Some(if d {
                        crate::states::Appearance::Dark
                    } else {
                        crate::states::Appearance::Light
                    });
                }
                if let Some(c) = &r.container {
                    let Some(box_) = self.query_container(node, c.name.as_deref()) else {
                        continue;
                    };
                    when.container_min = c.min.map(|w| (box_, w));
                    when.container_max = c.max.map(|w| (box_, w));
                }
                matched.push((r.specificity, k, r.order, when, r.decls.clone()));
            }
        }
        matched.sort_by_key(|m| (m.0, m.1, m.2));
        let mut list: Vec<(When, Declarations)> = matched.into_iter().map(|m| (m.3, m.4)).collect();
        if let Some(inline) = self
            .ident(node)
            .map(|i| i.inline.clone())
            .filter(|d| !d.is_empty())
        {
            list.push((When::default(), inline));
        }
        let had = self.nodes[node.0]
            .states
            .as_ref()
            .is_some_and(|s| !s.sheet.is_empty());
        if list.is_empty() && !had {
            return;
        }
        let width = list
            .iter()
            .any(|(w, _)| w.min_width.is_some() || w.max_width.is_some());
        let container = list.iter().any(|(w, _)| w.asks_container());
        let s = self.states_mut(node);
        if s.sheet == list {
            return;
        }
        s.sheet = list;
        s.width_rules |= width;
        s.container_rules = container;
        self.restyle(node);
    }

    /// The parts of a media query that cannot change while the sheet
    /// applies: they hold now.
    fn media_static(&self, m: &Media) -> bool {
        !m.never
            && m.reduce_motion.is_none_or(|r| r == self.reduce_motion())
            && m.portrait
                .is_none_or(|p| p == (self.viewport.1 >= self.viewport.0))
    }

    /// The box a `@container` rule on `node` asks about: its nearest
    /// ancestor that is a container (of this name, if named).
    fn query_container(&self, node: NodeId, name: Option<&str>) -> Option<NodeId> {
        self.ancestors(node).skip(1).find(|&a| {
            let s = &self.nodes[a.0].style;
            s.query_container && name.is_none_or(|n| s.container_name.as_deref() == Some(n))
        })
    }

    /// After layout: restyles what asks about containers' widths. Returns
    /// whether any style changed (to lay out again).
    pub(crate) fn restyle_for_containers(&mut self) -> bool {
        let ids: Vec<NodeId> = (0..self.nodes.len())
            .filter(|&i| {
                !self.nodes[i].removed
                    && self.nodes[i]
                        .states
                        .as_ref()
                        .is_some_and(|s| s.container_rules)
            })
            .map(|i| self.id_at(i))
            .collect();
        let mut changed = false;
        for id in ids {
            let before = self.style(id).clone();
            self.restyle(id);
            changed |= *self.style(id) != before;
        }
        changed
    }

    /// The width of `node`'s content box, as last laid out.
    pub fn content_width(&self, node: NodeId) -> f32 {
        let s = self.style(node);
        (self.rect(node).width - s.padding.horizontal() - s.border.horizontal()).max(0.0)
    }

    /// Whether `node` matches `c` by its structure; then the conditions on
    /// its state (and an ancestor's, as a group) under which it does.
    fn match_complex(&self, node: NodeId, c: &Complex) -> Option<When> {
        let mut when = When::default();
        let (last, _) = c.parts.last()?;
        if !self.match_compound(node, last) {
            return None;
        }
        for p in &last.pseudo {
            match p {
                Pseudo::Hover => when.hover = true,
                Pseudo::Active => when.active = true,
                Pseudo::Focus => when.focus = true,
                Pseudo::FocusVisible => when.focus_visible = true,
                Pseudo::FocusWithin => when.focus_within = true,
                Pseudo::Disabled => when.disabled = true,
                _ => {}
            }
        }
        // The rest, leftwards.
        let ancestor_state = self.match_left(node, &c.parts[..c.parts.len() - 1])?;
        if let Some((a, state)) = ancestor_state {
            when.group = Some((group_name(self, a), state));
        }
        Some(when)
    }

    /// Names the ancestor a rule's state is followed on, as the group the
    /// rule asks about (see [`group_name`]).
    fn name_group(&mut self, node: NodeId, c: &Complex) {
        if let Some(Some((a, _))) =
            self.match_left(node, &c.parts[..c.parts.len().saturating_sub(1)])
            && self.nodes[a.0].group.is_none()
        {
            self.nodes[a.0].group = Some(group_name(self, a));
        }
    }

    /// Whether `parts` (all but the subject, left to right) match leftwards
    /// from `node`; then the ancestor with a state pseudo-class, if one has
    /// (only one is followed).
    #[allow(clippy::type_complexity)]
    fn match_left(
        &self,
        node: NodeId,
        parts: &[(Compound, Option<Combinator>)],
    ) -> Option<Option<(NodeId, GroupState)>> {
        let Some(((compound, comb), rest)) = parts.split_last() else {
            return Some(None);
        };
        let comb = comb.unwrap_or(Combinator::Descendant);
        let state = compound.pseudo.iter().find_map(|p| match p {
            Pseudo::Hover => Some(GroupState::Hover),
            Pseudo::Active => Some(GroupState::Active),
            Pseudo::Focus | Pseudo::FocusVisible => Some(GroupState::Focus),
            Pseudo::FocusWithin => Some(GroupState::FocusWithin),
            _ => None,
        });
        let candidates: Vec<NodeId> = match comb {
            Combinator::Child => self.parent(node).into_iter().collect(),
            Combinator::Descendant => self.ancestors(node).skip(1).collect(),
            Combinator::Next | Combinator::Later => {
                let p = self.parent(node)?;
                let sibs = self.children(p);
                let at = sibs.iter().position(|&s| s == node)?;
                match comb {
                    Combinator::Next => at.checked_sub(1).map(|i| sibs[i]).into_iter().collect(),
                    _ => sibs[..at].iter().rev().copied().collect(),
                }
            }
        };
        for cand in candidates {
            if !self.match_compound(cand, compound) {
                continue;
            }
            if let Some(inner) = self.match_left(cand, rest) {
                let mine = state.map(|s| (cand, s));
                return Some(inner.or(mine));
            }
        }
        None
    }

    /// Whether `node` matches `c` by everything but its state.
    fn match_compound(&self, node: NodeId, c: &Compound) -> bool {
        let ident = self.ident(node);
        if let Some(t) = &c.tag
            && ident.and_then(|i| i.tag.as_deref()) != Some(t.as_str())
        {
            return false;
        }
        if let Some(id) = &c.id
            && ident.and_then(|i| i.id.as_deref()) != Some(id.as_str())
        {
            return false;
        }
        if !c.classes.iter().all(|k| self.has_class(node, k)) {
            return false;
        }
        // Among the boxes beside it (text is not an element).
        let place = || {
            let p = self.parent(node)?;
            let sibs: Vec<NodeId> = self
                .children(p)
                .iter()
                .copied()
                .filter(|&s| matches!(self.kind(s), crate::NodeKind::Box))
                .collect();
            let at = sibs.iter().position(|&s| s == node)?;
            Some((at, sibs.len()))
        };
        for p in &c.pseudo {
            let ok = match p {
                Pseudo::FirstChild => place().is_some_and(|(at, _)| at == 0),
                Pseudo::LastChild => place().is_some_and(|(at, n)| at + 1 == n),
                Pseudo::OnlyChild => place().is_some_and(|(_, n)| n == 1),
                Pseudo::NthChild(a, b) => place().is_some_and(|(at, _)| {
                    let i = at as i32 + 1;
                    if *a == 0 {
                        i == *b
                    } else {
                        (i - b) % a == 0 && (i - b) / a >= 0
                    }
                }),
                Pseudo::Empty => self.children(node).is_empty(),
                Pseudo::Root => node == self.root(),
                _ => true,
            };
            if !ok {
                return false;
            }
        }
        !c.not.iter().any(|n| self.match_compound(node, n))
    }
}

/// The group name an ancestor in a state is followed by: its own, or one
/// made for it.
fn group_name(ui: &Ui, node: NodeId) -> String {
    ui.nodes[node.0]
        .group
        .clone()
        .unwrap_or_else(|| format!("\u{0}sheet-{}-{}", node.0, node.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_read_and_weigh() {
        let c = parse_selector("ul > li.item:first-child:not(.done)").unwrap();
        assert_eq!(c.parts.len(), 2);
        assert_eq!(c.parts[0].1, Some(Combinator::Child));
        assert_eq!(specificity(&c), (0, 3, 2));
        assert_eq!(specificity(&parse_selector("#a .b c").unwrap()), (1, 1, 1));
        assert!(parse_selector("a::before").is_none());
        assert_eq!(nth("2n+1"), Some((2, 1)));
        assert_eq!(nth("-n + 3"), Some((-1, 3)));
        assert_eq!(nth("even"), Some((2, 0)));
        assert_eq!(nth("4"), Some((0, 4)));
    }

    #[test]
    fn a_sheet_keeps_what_it_can_and_says_what_it_cannot() {
        let s = Stylesheet::parse(
            "/* x */ a, b:hover { color: red; frobnicate: 3 } @font-face { src: x } @media (min-width: 10px) and (max-width: 20px) { c { opacity: 0.5 !important } }",
        )
        .unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s.rules[0].decls, [("color".into(), "red".into())]);
        assert_eq!(s.rules[2].media.min_width, Some(10.0));
        assert_eq!(s.rules[2].decls[0].1, "0.5");
        assert_eq!(s.warnings.len(), 2, "{:?}", s.warnings);
        assert!(Stylesheet::parse("a { color: red").is_err());
    }
}
