//! Reading a template: HTML's elements and attributes, Svelte's `{…}`
//! blocks and directives.

use std::rc::Rc;

use super::expr::{parse_expr, parse_stmt, Expr, Stmt};
use super::MarkupError;

#[derive(Debug, Clone)]
pub(crate) enum Node {
    Element {
        tag: String,
        attrs: Vec<Attr>,
        children: Vec<Node>,
    },
    Text(Vec<Piece>),
    If {
        arms: Vec<(Expr, Vec<Node>)>,
        otherwise: Vec<Node>,
    },
    Each {
        list: Expr,
        item: String,
        index: Option<String>,
        key: Option<Expr>,
        body: Vec<Node>,
        otherwise: Vec<Node>,
        id: usize,
    },
    /// A component's `<slot/>`: what its user put inside it.
    Slot,
}

#[derive(Debug, Clone)]
pub(crate) enum Piece {
    Lit(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub(crate) enum Attr {
    /// `name="text {expr}"`, `name={expr}`, or `name` alone (`None`).
    Value(String, Option<Vec<Piece>>),
    On(String, Rc<Stmt>),
    Bind(String, Expr),
    Class(String, Expr),
    Style(String, Vec<Piece>),
}

/// What ended a run of nodes.
#[derive(Debug, PartialEq)]
enum End {
    Input,
    Close(String),
    ElseIf(String),
    Else,
    IfClosed,
    EachClosed,
}

pub(crate) struct Parsed {
    pub nodes: Vec<Node>,
    /// The text of its `<style>` elements.
    pub style: String,
    pub warnings: Vec<String>,
}

struct Reader<'a> {
    src: &'a str,
    at: usize,
    style: String,
    warnings: Vec<String>,
    eaches: usize,
}

const VOID: [&str; 13] = [
    "input", "br", "hr", "img", "meta", "link", "area", "col", "embed", "source", "track", "wbr",
    "slot",
];

pub(crate) fn parse(src: &str) -> Result<Parsed, MarkupError> {
    let mut r = Reader {
        src,
        at: 0,
        style: String::new(),
        warnings: vec![],
        eaches: 0,
    };
    let (nodes, end) = r.nodes()?;
    match end {
        End::Input => Ok(Parsed {
            nodes,
            style: r.style,
            warnings: r.warnings,
        }),
        End::Close(t) => Err(r.error(format!("`</{t}>` closes nothing"))),
        other => Err(r.error(format!("`{other:?}` outside its block"))),
    }
}

impl Reader<'_> {
    fn error(&self, message: String) -> MarkupError {
        let before = &self.src[..self.at.min(self.src.len())];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        MarkupError { line, col, message }
    }

    fn rest(&self) -> &str {
        &self.src[self.at..]
    }

    fn starts(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    fn skip_ws(&mut self) {
        let n = self.rest().len() - self.rest().trim_start().len();
        self.at += n;
    }

    /// The text up to the `}` closing a `{` just read, strings and inner
    /// braces skipped.
    fn braced(&mut self) -> Result<String, MarkupError> {
        let start = self.at;
        let (mut depth, mut quote) = (1, None);
        for (i, c) in self.rest().char_indices() {
            match c {
                '"' | '\'' | '`' if quote == Some(c) => quote = None,
                '"' | '\'' | '`' if quote.is_none() => quote = Some(c),
                '{' if quote.is_none() => depth += 1,
                '}' if quote.is_none() => {
                    depth -= 1;
                    if depth == 0 {
                        let inner = self.src[start..start + i].to_owned();
                        self.at = start + i + 1;
                        return Ok(inner);
                    }
                }
                _ => {}
            }
        }
        Err(self.error("a `{` is never closed".into()))
    }

    fn expr(&self, text: &str) -> Result<Expr, MarkupError> {
        parse_expr(text.trim()).map_err(|m| self.error(format!("in `{{{}}}`: {m}", text.trim())))
    }

    fn nodes(&mut self) -> Result<(Vec<Node>, End), MarkupError> {
        let mut out = vec![];
        loop {
            if self.at >= self.src.len() {
                return Ok((out, End::Input));
            }
            if self.starts("<!--") {
                let end = self
                    .rest()
                    .find("-->")
                    .ok_or_else(|| self.error("a comment is never closed".into()))?;
                self.at += end + 3;
            } else if self.starts("</") {
                self.at += 2;
                let end = self
                    .rest()
                    .find('>')
                    .ok_or_else(|| self.error("a closing tag is never ended".into()))?;
                let name = self.rest()[..end].trim().to_owned();
                self.at += end + 1;
                return Ok((out, End::Close(name)));
            } else if self.starts("<") {
                if let Some(n) = self.element()? {
                    out.push(n);
                }
            } else if self.starts("{") {
                self.at += 1;
                let inner = self.braced()?;
                let t = inner.trim();
                if let Some(cond) = t.strip_prefix("#if ") {
                    out.push(self.if_block(cond)?);
                } else if let Some(head) = t.strip_prefix("#each ") {
                    out.push(self.each_block(head)?);
                } else if let Some(cond) = t.strip_prefix(":else if ") {
                    return Ok((out, End::ElseIf(cond.to_owned())));
                } else if t == ":else" {
                    return Ok((out, End::Else));
                } else if t == "/if" {
                    return Ok((out, End::IfClosed));
                } else if t == "/each" {
                    return Ok((out, End::EachClosed));
                } else if t.starts_with('#')
                    || t.starts_with('/')
                    || t.starts_with(':')
                    || t.starts_with('@')
                {
                    return Err(self.error(format!("`{{{t}}}` is not a block this reads")));
                } else {
                    let e = self.expr(t)?;
                    push_piece(&mut out, Piece::Expr(e));
                }
            } else {
                let end = self.rest().find(['<', '{']).unwrap_or(self.rest().len());
                let text = decode(&self.rest()[..end]);
                self.at += end;
                push_piece(&mut out, Piece::Lit(text));
            }
        }
    }

    fn if_block(&mut self, cond: &str) -> Result<Node, MarkupError> {
        let mut arms = vec![];
        let mut cond = self.expr(cond)?;
        loop {
            let (body, end) = self.nodes()?;
            match end {
                End::ElseIf(next) => {
                    arms.push((cond, tidy(body)));
                    cond = self.expr(&next)?;
                }
                End::Else => {
                    arms.push((cond, tidy(body)));
                    let (otherwise, end) = self.nodes()?;
                    if end != End::IfClosed {
                        return Err(self.error("`{:else}` is not followed by `{/if}`".into()));
                    }
                    return Ok(Node::If {
                        arms,
                        otherwise: tidy(otherwise),
                    });
                }
                End::IfClosed => {
                    arms.push((cond, tidy(body)));
                    return Ok(Node::If {
                        arms,
                        otherwise: vec![],
                    });
                }
                _ => return Err(self.error("`{#if}` is never closed by `{/if}`".into())),
            }
        }
    }

    fn each_block(&mut self, head: &str) -> Result<Node, MarkupError> {
        // `list as item, i (key)`
        let (list, rest) = head
            .rsplit_once(" as ")
            .ok_or_else(|| self.error(format!("`{{#each {head}}}` needs `as`")))?;
        let (names, key) = match rest.find('(') {
            Some(i) => (&rest[..i], Some(rest[i + 1..].trim().trim_end_matches(')'))),
            None => (rest, None),
        };
        let mut names = names.split(',').map(str::trim);
        let item = names
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("item")
            .to_owned();
        let index = names.next().map(str::to_owned);
        let list = self.expr(list)?;
        let key = key.map(|k| self.expr(k)).transpose()?;
        let (body, end) = self.nodes()?;
        let (body, otherwise) = match end {
            End::EachClosed => (body, vec![]),
            End::Else => {
                let (o, end) = self.nodes()?;
                if end != End::EachClosed {
                    return Err(self.error("`{:else}` is not followed by `{/each}`".into()));
                }
                (body, o)
            }
            _ => return Err(self.error("`{#each}` is never closed by `{/each}`".into())),
        };
        self.eaches += 1;
        Ok(Node::Each {
            list,
            item,
            index,
            key,
            body: tidy(body),
            otherwise: tidy(otherwise),
            id: self.eaches,
        })
    }

    /// An element, or `None` for one that is not shown (`<style>`,
    /// `<script>`).
    fn element(&mut self) -> Result<Option<Node>, MarkupError> {
        self.at += 1;
        let name_len = self
            .rest()
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(self.rest().len());
        let tag = self.rest()[..name_len].to_owned();
        if tag.is_empty() {
            return Err(self.error("`<` with no tag".into()));
        }
        self.at += name_len;
        let mut attrs = vec![];
        let self_closing;
        loop {
            self.skip_ws();
            if self.starts("/>") {
                self.at += 2;
                self_closing = true;
                break;
            }
            if self.starts(">") {
                self.at += 1;
                self_closing = false;
                break;
            }
            if self.at >= self.src.len() {
                return Err(self.error(format!("`<{tag}` is never ended")));
            }
            attrs.push(self.attr()?);
        }
        let lower = tag.to_lowercase();
        if lower == "style" || lower == "script" {
            let close = format!("</{lower}>");
            let end = self
                .rest()
                .find(&close)
                .ok_or_else(|| self.error(format!("`<{lower}>` is never closed")))?;
            let body = self.rest()[..end].to_owned();
            self.at += end + close.len();
            if lower == "style" {
                self.style.push_str(&body);
                self.style.push('\n');
            } else {
                self.warnings.push(
                    "`<script>` is left out: the state and its actions are Rust's (see `Model`)"
                        .into(),
                );
            }
            return Ok(None);
        }
        if lower == "slot" {
            return Ok(Some(Node::Slot));
        }
        let children = if self_closing || VOID.contains(&lower.as_str()) {
            vec![]
        } else {
            let (children, end) = self.nodes()?;
            match end {
                End::Close(t) if t == tag => tidy(children),
                End::Close(t) => {
                    return Err(self.error(format!("`<{tag}>` is closed by `</{t}>`")));
                }
                _ => return Err(self.error(format!("`<{tag}>` is never closed"))),
            }
        };
        let tag = if tag.chars().next().is_some_and(char::is_uppercase) {
            tag
        } else {
            lower
        };
        Ok(Some(Node::Element {
            tag,
            attrs,
            children,
        }))
    }

    fn attr(&mut self) -> Result<Attr, MarkupError> {
        // `{name}`: `name={name}`.
        if self.starts("{") {
            self.at += 1;
            let inner = self.braced()?;
            let name = inner.trim().to_owned();
            let e = self.expr(&name)?;
            return Ok(Attr::Value(name, Some(vec![Piece::Expr(e)])));
        }
        let len = self
            .rest()
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(self.rest().len());
        let name = self.rest()[..len].to_owned();
        if name.is_empty() {
            return Err(self.error("an attribute with no name".into()));
        }
        self.at += len;
        self.skip_ws();
        // A handler: its statements' text as it is.
        if let Some(event) = name.strip_prefix("on:") {
            let text = if self.starts("=") {
                self.at += 1;
                self.skip_ws();
                self.raw_value()?
            } else {
                // `on:click` alone forwards nothing here: it does nothing.
                String::new()
            };
            let stmt = if text.trim().is_empty() {
                super::expr::Stmt::Seq(vec![])
            } else {
                parse_stmt(&text).map_err(|m| self.error(format!("in `on:{event}`: {m}")))?
            };
            return Ok(Attr::On(event.to_owned(), Rc::new(stmt)));
        }
        let value: Option<Vec<Piece>> = if self.starts("=") {
            self.at += 1;
            self.skip_ws();
            Some(self.attr_value()?)
        } else {
            None
        };
        let one_expr = |v: &Option<Vec<Piece>>| -> Option<Expr> {
            match v.as_deref() {
                Some([Piece::Expr(e)]) => Some(e.clone()),
                _ => None,
            }
        };
        if let Some(prop) = name.strip_prefix("bind:") {
            let e = match one_expr(&value) {
                Some(e) => e,
                // `bind:value` alone binds the field of that name.
                None if value.is_none() => self.expr(prop)?,
                None => return Err(self.error(format!("`bind:{prop}` takes `{{place}}`"))),
            };
            return Ok(Attr::Bind(prop.to_owned(), e));
        }
        if let Some(class) = name.strip_prefix("class:") {
            let e = match one_expr(&value) {
                Some(e) => e,
                None => self.expr(class)?,
            };
            return Ok(Attr::Class(class.to_owned(), e));
        }
        if let Some(prop) = name.strip_prefix("style:") {
            return Ok(Attr::Style(prop.to_owned(), value.unwrap_or_default()));
        }
        Ok(Attr::Value(name, value))
    }

    /// An attribute's value as written: inside its braces or quotes.
    fn raw_value(&mut self) -> Result<String, MarkupError> {
        if self.starts("{") {
            self.at += 1;
            return self.braced();
        }
        match self.rest().chars().next() {
            Some(q @ ('"' | '\'')) => {
                self.at += 1;
                let end = self
                    .rest()
                    .find(q)
                    .ok_or_else(|| self.error("an attribute's value is never closed".into()))?;
                let text = self.rest()[..end].to_owned();
                self.at += end + 1;
                // `on:click="{save}"`: the braces too
                let t = text.trim();
                Ok(t.strip_prefix('{')
                    .and_then(|t| t.strip_suffix('}'))
                    .unwrap_or(t)
                    .to_owned())
            }
            _ => Err(self.error("a handler takes `{…}`".into())),
        }
    }

    fn attr_value(&mut self) -> Result<Vec<Piece>, MarkupError> {
        if self.starts("{") {
            self.at += 1;
            let inner = self.braced()?;
            // a handler's text is read again by `on:`; an expression here
            return Ok(match self.expr(&inner) {
                Ok(e) => vec![Piece::Expr(e)],
                Err(_) => vec![Piece::Lit(inner)],
            });
        }
        let q = self.rest().chars().next();
        if let Some(q @ ('"' | '\'')) = q {
            self.at += 1;
            let end = self
                .rest()
                .find(q)
                .ok_or_else(|| self.error("an attribute's value is never closed".into()))?;
            let text = self.rest()[..end].to_owned();
            self.at += end + 1;
            return self.pieces(&text);
        }
        let end = self
            .rest()
            .find(|c: char| c.is_whitespace() || c == '>')
            .unwrap_or(self.rest().len());
        let text = self.rest()[..end].trim_end_matches('/').to_owned();
        self.at += text.len();
        self.pieces(&text)
    }

    /// Text with `{expr}`s in it.
    fn pieces(&self, text: &str) -> Result<Vec<Piece>, MarkupError> {
        let mut out = vec![];
        let mut rest = text;
        while let Some(i) = rest.find('{') {
            if i > 0 {
                out.push(Piece::Lit(decode(&rest[..i])));
            }
            let close = rest[i..]
                .find('}')
                .ok_or_else(|| self.error("a `{` in an attribute is never closed".into()))?;
            out.push(Piece::Expr(self.expr(&rest[i + 1..i + close])?));
            rest = &rest[i + close + 1..];
        }
        if !rest.is_empty() || out.is_empty() {
            out.push(Piece::Lit(decode(rest)));
        }
        Ok(out)
    }
}

/// HTML's entities, those text uses.
fn decode(t: &str) -> String {
    if !t.contains('&') {
        return t.to_owned();
    }
    t.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&lbrace;", "{")
        .replace("&rbrace;", "}")
        .replace("&amp;", "&")
}

/// Adds to the text at the end of `out`, or starts text there.
fn push_piece(out: &mut Vec<Node>, p: Piece) {
    if let Some(Node::Text(pieces)) = out.last_mut() {
        pieces.push(p);
    } else {
        out.push(Node::Text(vec![p]));
    }
}

/// Text as a page lays it out: runs of white space one space, none at the
/// start and end of an element, and text of only white space between
/// elements kept as one space.
fn tidy(mut nodes: Vec<Node>) -> Vec<Node> {
    for n in nodes.iter_mut() {
        if let Node::Text(pieces) = n {
            for p in pieces.iter_mut() {
                if let Piece::Lit(t) = p {
                    let collapsed: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    let lead = t.starts_with(char::is_whitespace) && !collapsed.is_empty();
                    let trail = t.ends_with(char::is_whitespace) && !collapsed.is_empty();
                    *t = format!(
                        "{}{}{}",
                        if lead { " " } else { "" },
                        if collapsed.is_empty() && !t.is_empty() {
                            " "
                        } else {
                            &collapsed
                        },
                        if trail { " " } else { "" }
                    );
                }
            }
        }
    }
    let n = nodes.len();
    for (i, node) in nodes.iter_mut().enumerate() {
        if let Node::Text(pieces) = node {
            if i == 0
                && let Some(Piece::Lit(t)) = pieces.first_mut()
            {
                *t = t.trim_start().to_owned();
            }
            if i + 1 == n
                && let Some(Piece::Lit(t)) = pieces.last_mut()
            {
                *t = t.trim_end().to_owned();
            }
        }
    }
    nodes.retain(|n| match n {
        Node::Text(p) => !p.iter().all(|p| matches!(p, Piece::Lit(t) if t.is_empty())),
        _ => true,
    });
    nodes
}

/// The top level tidied as an element's children are.
pub(crate) fn tidy_top(nodes: Vec<Node>) -> Vec<Node> {
    tidy(nodes)
}
