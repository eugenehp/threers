//! Markdown shown as a UI: CommonMark's blocks and inlines, and GitHub's
//! tables, task lists and strikethrough — as headings, paragraphs that wrap
//! with their emphasis, code and links in them, lists, quotes, code blocks
//! and tables, each read by assistive technology as what it is.
//!
//! A paragraph is one text node with styled runs, so it wraps as text does
//! and its links are pressed where they are drawn ([`Ui::link_under`]);
//! [`markdown`] calls `on_link` with a link's target when one is clicked,
//! and offers each paragraph's links to assistive technology as actions.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::markdown::markdown;
//! use threers_ui::{FixedWidthText, Role, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Vec<String>> = Input::new();
//! let root = ui.root();
//! let md = markdown(&mut ui, &mut input, root, "# Notes\n\nSee **the** [guide](https://example.com).\n\n- one\n- two\n",
//!     |opened: &mut Vec<String>, _, url| opened.push(url.to_owned()));
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! let tree = ui.accessibility_tree();
//! assert!(tree.iter().any(|a| a.role == Role::Heading(1) && a.name == "Notes"));
//! assert_eq!(tree.iter().filter(|a| a.role == Role::ListItem).count(), 2);
//! let _ = md;
//! ```

use std::rc::Rc;

use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::rich_text::TextRun;
use crate::tree::{NodeId, Ui};
use crate::{style, FontWeight, Role, Semantics};

/// A block of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>),
    /// Fenced or indented code, and its language if named.
    Code(Option<String>, String),
    Quote(Vec<Block>),
    /// Items, numbered from this if ordered.
    List(Option<u64>, Vec<Item>),
    Rule,
    /// Header cells, how each column aligns (`None`: start), and rows.
    Table(
        Vec<Vec<Inline>>,
        Vec<Option<crate::TextAlign>>,
        Vec<Vec<Vec<Inline>>>,
    ),
    /// An image on a line of its own: alt text and source.
    Image(String, String),
}

/// An item of a list: its blocks, and whether it is a task done (`Some`).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

/// A run of text inside a block.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    Link(String, Vec<Inline>),
    /// Alt text and source (inside a paragraph: shown as its alt text).
    Image(String, String),
    Break,
}

/// Reads Markdown into blocks.
pub fn parse(src: &str) -> Vec<Block> {
    let lines: Vec<&str> = src.lines().collect();
    blocks(&lines)
}

fn indent_of(l: &str) -> usize {
    l.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// A list item's marker: whether ordered (and its number), and how far in
/// its content starts.
fn list_marker(l: &str) -> Option<(Option<u64>, usize)> {
    let ind = indent_of(l);
    let t = l.trim_start();
    if let Some(rest) = t.strip_prefix(['-', '*', '+'])
        && (rest.starts_with(' ') || rest.is_empty())
    {
        return Some((None, ind + 2));
    }
    let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() && digits.len() < 10 {
        let rest = &t[digits.len()..];
        if let Some(r) = rest.strip_prefix(['.', ')'])
            && (r.starts_with(' ') || r.is_empty())
        {
            return Some((digits.parse().ok(), ind + digits.len() + 2));
        }
    }
    None
}

fn is_rule(t: &str) -> bool {
    let t: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

fn table_cells(l: &str) -> Vec<String> {
    let t = l.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let mut cells = vec![];
    let mut cur = String::new();
    let mut esc = false;
    for c in t.chars() {
        match c {
            '\\' if !esc => esc = true,
            '|' if !esc => cells.push(std::mem::take(&mut cur).trim().to_owned()),
            c => {
                if esc && c != '|' {
                    cur.push('\\');
                }
                cur.push(c);
                esc = false;
            }
        }
    }
    cells.push(cur.trim().to_owned());
    cells
}

fn table_align(l: &str) -> Option<Vec<Option<crate::TextAlign>>> {
    if !l.contains('-') || !l.contains('|') {
        return None;
    }
    table_cells(l)
        .iter()
        .map(|c| {
            let c = c.trim();
            if c.is_empty() || !c.chars().all(|ch| matches!(ch, '-' | ':')) || !c.contains('-') {
                return None;
            }
            Some(match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => Some(crate::TextAlign::Center),
                (false, true) => Some(crate::TextAlign::End),
                _ => None,
            })
        })
        .collect()
}

fn blocks(lines: &[&str]) -> Vec<Block> {
    let mut out = vec![];
    let mut i = 0;
    let mut para: Vec<&str> = vec![];
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            let text = para.join("\n");
            out.push(Block::Paragraph(inlines(&text)));
            para.clear();
        }
    };
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        if t.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        // Fenced code.
        if let Some(fence) = ["```", "~~~"].iter().find(|f| t.starts_with(**f)) {
            flush(&mut para, &mut out);
            let lang = t[3..].trim();
            let mut code = vec![];
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with(fence) {
                code.push(lines[i]);
                i += 1;
            }
            i += 1;
            out.push(Block::Code(
                (!lang.is_empty()).then(|| lang.to_owned()),
                code.join("\n"),
            ));
            continue;
        }
        // Indented code, not inside a paragraph.
        if para.is_empty() && indent_of(l) >= 4 {
            let mut code = vec![];
            while i < lines.len() && (indent_of(lines[i]) >= 4 || lines[i].trim().is_empty()) {
                code.push(lines[i].get(4.min(lines[i].len())..).unwrap_or(""));
                i += 1;
            }
            while code.last().is_some_and(|c| c.trim().is_empty()) {
                code.pop();
            }
            out.push(Block::Code(None, code.join("\n")));
            continue;
        }
        // A heading.
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with([' '])
            || (1..=6).contains(&hashes) && t.len() == hashes
        {
            flush(&mut para, &mut out);
            let text = t[hashes..].trim().trim_end_matches('#').trim();
            out.push(Block::Heading(hashes as u8, inlines(text)));
            i += 1;
            continue;
        }
        // Setext: a paragraph's line underlined.
        if !para.is_empty()
            && (t.chars().all(|c| c == '=') || (t.chars().all(|c| c == '-') && t.len() >= 2))
        {
            let level = if t.starts_with('=') { 1 } else { 2 };
            let text = para.join(" ");
            para.clear();
            out.push(Block::Heading(level, inlines(&text)));
            i += 1;
            continue;
        }
        if is_rule(t) {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        // A quote: its lines, and those that run on lazily.
        if t.starts_with('>') {
            flush(&mut para, &mut out);
            let mut inner = vec![];
            while i < lines.len() && !lines[i].trim().is_empty() {
                let lt = lines[i].trim_start();
                inner.push(
                    lt.strip_prefix('>')
                        .map_or(lt, |r| r.strip_prefix(' ').unwrap_or(r)),
                );
                i += 1;
            }
            out.push(Block::Quote(blocks(&inner)));
            continue;
        }
        // A table: a row, then its alignment row.
        if t.contains('|')
            && let Some(align) = lines.get(i + 1).and_then(|n| table_align(n))
        {
            let head = table_cells(l);
            if head.len() == align.len() {
                flush(&mut para, &mut out);
                i += 2;
                let mut rows = vec![];
                while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                    let mut cells = table_cells(lines[i]);
                    cells.resize(head.len(), String::new());
                    rows.push(cells.iter().map(|c| inlines(c)).collect());
                    i += 1;
                }
                out.push(Block::Table(
                    head.iter().map(|c| inlines(c)).collect(),
                    align,
                    rows,
                ));
                continue;
            }
        }
        // A list: items while markers of its kind come.
        if let Some((start, _)) = list_marker(l).filter(|_| para.is_empty() || indent_of(l) < 4) {
            flush(&mut para, &mut out);
            let ordered = start.is_some();
            let base = indent_of(l);
            let mut items = vec![];
            while i < lines.len() {
                let Some((s, content)) = list_marker(lines[i]) else {
                    break;
                };
                if s.is_some() != ordered || indent_of(lines[i]) != base {
                    break;
                }
                // The item's lines: its first, then what is indented under it
                // (blank lines between too, if more follows indented).
                let first = &lines[i][content.min(lines[i].len())..];
                let mut body: Vec<String> = vec![first.to_owned()];
                i += 1;
                while i < lines.len() {
                    let n = lines[i];
                    if n.trim().is_empty() {
                        if lines
                            .get(i + 1)
                            .is_some_and(|m| indent_of(m) >= content && !m.trim().is_empty())
                        {
                            body.push(String::new());
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    if indent_of(n) >= content {
                        body.push(n.chars().skip(content).collect());
                    } else if list_marker(n).is_none() && !n.trim_start().starts_with(['#', '>']) {
                        // lazy continuation of its paragraph
                        body.push(n.trim().to_owned());
                    } else {
                        break;
                    }
                    i += 1;
                }
                let mut task = None;
                if let Some(rest) = body[0].strip_prefix("[ ] ") {
                    task = Some(false);
                    body[0] = rest.to_owned();
                } else if let Some(rest) = body[0]
                    .strip_prefix("[x] ")
                    .or_else(|| body[0].strip_prefix("[X] "))
                {
                    task = Some(true);
                    body[0] = rest.to_owned();
                }
                let refs: Vec<&str> = body.iter().map(String::as_str).collect();
                items.push(Item {
                    task,
                    blocks: blocks(&refs),
                });
            }
            out.push(Block::List(start, items));
            continue;
        }
        // An image alone on its line.
        if para.is_empty()
            && let [Inline::Image(alt, src)] = &inlines(t)[..]
        {
            out.push(Block::Image(alt.clone(), src.clone()));
            i += 1;
            continue;
        }
        para.push(l.trim_start());
        i += 1;
    }
    flush(&mut para, &mut out);
    out
}

/// Inline Markdown into runs: emphasis, code, links, images, breaks.
pub fn inlines(text: &str) -> Vec<Inline> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![];
    inline_into(&chars, &mut out);
    merge_text(out)
}

fn merge_text(v: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = vec![];
    for i in v {
        match (out.last_mut(), i) {
            (Some(Inline::Text(a)), Inline::Text(b)) => a.push_str(&b),
            (_, i) => out.push(i),
        }
    }
    out
}

/// Where `close` (a delimiter of `n` characters) ends what starts at
/// `from`, not inside code.
fn find_close(c: &[char], from: usize, close: &[char]) -> Option<usize> {
    let mut i = from;
    while i + close.len() <= c.len() {
        if c[i] == '\\' {
            i += 2;
            continue;
        }
        if c[i] == '`' {
            let ticks = c[i..].iter().take_while(|&&t| t == '`').count();
            let after = i + ticks;
            match (after..c.len()).find(|&j| c[j..].starts_with(&vec!['`'; ticks][..])) {
                Some(j) => {
                    i = j + ticks;
                    continue;
                }
                None => {
                    i = after;
                    continue;
                }
            }
        }
        if c[i..].starts_with(close) && i > from && !c[i - 1].is_whitespace() {
            // At the end of a run of them: `***` closes `*c*` inside `**`.
            let run = c[i..].iter().take_while(|&&x| x == close[0]).count();
            return Some(i + run - close.len());
        }
        i += 1;
    }
    None
}

/// `[text](target)` or `![alt](src)` starting at `i` (on the `[`): the
/// text's end, the target, and where it all ends.
fn link_at(c: &[char], i: usize) -> Option<(usize, String, usize)> {
    let mut depth = 0;
    let mut j = i;
    while j < c.len() {
        match c[j] {
            '\\' => j += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        j += 1;
    }
    if j >= c.len() || c.get(j + 1) != Some(&'(') {
        return None;
    }
    let close = (j + 2..c.len()).find(|&k| c[k] == ')')?;
    let inside: String = c[j + 2..close].iter().collect();
    // `(url "title")`: the url
    let target = inside
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(['<', '>'])
        .to_owned();
    Some((j, target, close + 1))
}

fn inline_into(c: &[char], out: &mut Vec<Inline>) {
    let mut i = 0;
    let mut text = String::new();
    let push = |text: &mut String, out: &mut Vec<Inline>| {
        if !text.is_empty() {
            out.push(Inline::Text(std::mem::take(text)));
        }
    };
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' if i + 1 < c.len() && c[i + 1] == '\n' => {
                push(&mut text, out);
                out.push(Inline::Break);
                i += 2;
            }
            '\\' if i + 1 < c.len() && c[i + 1].is_ascii_punctuation() => {
                text.push(c[i + 1]);
                i += 2;
            }
            '\n' => {
                // Two spaces before a line's end: a break; else a space.
                if text.ends_with("  ") {
                    let t = text.trim_end().to_owned();
                    text = t;
                    push(&mut text, out);
                    out.push(Inline::Break);
                } else {
                    let t = text.trim_end().to_owned();
                    text = t;
                    text.push(' ');
                }
                i += 1;
            }
            '`' => {
                let ticks = c[i..].iter().take_while(|&&t| t == '`').count();
                let run = vec!['`'; ticks];
                let end = (i + ticks..c.len())
                    .find(|&j| c[j..].starts_with(&run[..]) && c.get(j + ticks) != Some(&'`'));
                match end {
                    Some(j) => {
                        push(&mut text, out);
                        let code: String = c[i + ticks..j].iter().collect();
                        let code =
                            if code.starts_with(' ') && code.ends_with(' ') && code.trim() != "" {
                                code[1..code.len() - 1].to_owned()
                            } else {
                                code
                            };
                        out.push(Inline::Code(code.replace('\n', " ")));
                        i = j + ticks;
                    }
                    None => {
                        text.extend(&run);
                        i += ticks;
                    }
                }
            }
            '!' if c.get(i + 1) == Some(&'[') => match link_at(c, i + 1) {
                Some((close, src, end)) => {
                    push(&mut text, out);
                    let alt: String = c[i + 2..close].iter().collect();
                    out.push(Inline::Image(alt, src));
                    i = end;
                }
                None => {
                    text.push('!');
                    i += 1;
                }
            },
            '[' => match link_at(c, i) {
                Some((close, target, end)) => {
                    push(&mut text, out);
                    let mut inner = vec![];
                    inline_into(&c[i + 1..close], &mut inner);
                    out.push(Inline::Link(target, merge_text(inner)));
                    i = end;
                }
                None => {
                    text.push('[');
                    i += 1;
                }
            },
            '<' if c[i..].iter().position(|&x| x == '>').is_some_and(|e| {
                let inner: String = c[i + 1..i + e].iter().collect();
                inner.starts_with("http://")
                    || inner.starts_with("https://")
                    || inner.starts_with("mailto:")
            }) =>
            {
                let e = c[i..].iter().position(|&x| x == '>').unwrap();
                let url: String = c[i + 1..i + e].iter().collect();
                push(&mut text, out);
                out.push(Inline::Link(url.clone(), vec![Inline::Text(url)]));
                i += e + 1;
            }
            '*' | '_' | '~' => {
                let n = c[i..].iter().take_while(|&&t| t == ch).count();
                // `_` inside a word is a letter, not emphasis.
                let in_word = ch == '_' && i > 0 && c[i - 1].is_alphanumeric();
                let opens = c.get(i + n).is_some_and(|x| !x.is_whitespace());
                let size = if ch == '~' { 2 } else { n.min(2) };
                if in_word || !opens || (ch == '~' && n < 2) {
                    text.extend(std::iter::repeat_n(ch, n));
                    i += n;
                    continue;
                }
                let delim = vec![ch; size];
                match find_close(c, i + size, &delim) {
                    Some(j) => {
                        push(&mut text, out);
                        let mut inner = vec![];
                        inline_into(&c[i + size..j], &mut inner);
                        let inner = merge_text(inner);
                        out.push(match (ch, size) {
                            ('~', _) => Inline::Strike(inner),
                            (_, 2) => Inline::Strong(inner),
                            _ => Inline::Emphasis(inner),
                        });
                        i = j + size;
                    }
                    None => {
                        text.extend(std::iter::repeat_n(ch, size));
                        i += size;
                    }
                }
            }
            _ => {
                text.push(ch);
                i += 1;
            }
        }
    }
    push(&mut text, out);
}

/// Inlines as text and its runs; and the links, with their text.
fn runs_of(
    ui: &Ui,
    inl: &[Inline],
    text: &mut String,
    runs: &mut Vec<TextRun>,
    links: &mut Vec<(String, String)>,
    base: &TextRun,
) {
    for i in inl {
        match i {
            Inline::Text(t) => {
                text.push_str(t);
                runs.push(TextRun {
                    len: t.len(),
                    ..base.clone()
                });
            }
            Inline::Break => {
                text.push('\n');
                runs.push(TextRun {
                    len: 1,
                    ..base.clone()
                });
            }
            Inline::Code(t) => {
                text.push_str(t);
                runs.push(TextRun {
                    len: t.len(),
                    background: Some(ui.token(Token::Separator)),
                    ..base.clone()
                });
            }
            Inline::Image(alt, _) => {
                text.push_str(alt);
                runs.push(TextRun {
                    len: alt.len(),
                    italic: Some(true),
                    ..base.clone()
                });
            }
            Inline::Strong(inner) => {
                let b = TextRun {
                    weight: Some(FontWeight::Bold),
                    ..base.clone()
                };
                runs_of(ui, inner, text, runs, links, &b);
            }
            Inline::Emphasis(inner) => {
                let b = TextRun {
                    italic: Some(true),
                    ..base.clone()
                };
                runs_of(ui, inner, text, runs, links, &b);
            }
            Inline::Strike(inner) => {
                let b = TextRun {
                    line_through: Some(true),
                    ..base.clone()
                };
                runs_of(ui, inner, text, runs, links, &b);
            }
            Inline::Link(target, inner) => {
                let start = text.len();
                let b = TextRun {
                    link: Some(target.clone()),
                    color: Some(ui.token(Token::AccentText)),
                    underline: Some(false),
                    ..base.clone()
                };
                runs_of(ui, inner, text, runs, links, &b);
                links.push((text[start..].to_owned(), target.clone()));
            }
        }
    }
}

/// A shown document's nodes.
#[derive(Debug, Clone)]
pub struct Markdown {
    /// The box holding it.
    pub root: NodeId,
    /// Each text node, for finding links in it.
    pub texts: Vec<NodeId>,
}

type OnLink<S> = Rc<dyn Fn(&mut S, &mut Ui, &str)>;

/// Shows Markdown `src` under `parent`; `on_link` gets a link's target when
/// it is clicked (or chosen by assistive technology). See the
/// [module docs](self).
pub fn markdown<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    src: &str,
    on_link: impl Fn(&mut S, &mut Ui, &str) + 'static,
) -> Markdown {
    let root = ui.add_box(
        parent,
        style! { display: flex; flex-direction: column; gap: 10px; min-width: 0; },
    );
    let on_link: OnLink<S> = Rc::new(on_link);
    let mut texts = vec![];
    let doc = parse(src);
    for b in &doc {
        block(ui, input, root, b, &on_link, &mut texts);
    }
    // A click on a link: the app follows it.
    let f = on_link.clone();
    input.on(root, Phase::Bubble, move |s, ui, e, cx| {
        if let Event::Click { x, y, .. } = *e
            && let Some((n, target)) = ui.link_under(x, y)
            && ui.ancestors(n).any(|a| a == root)
        {
            f(s, ui, &target);
            cx.stop_propagation();
        }
    });
    Markdown { root, texts }
}

/// A run of inlines as a wrapping text node under `parent`, its links
/// offered to assistive technology.
fn text_node<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    inl: &[Inline],
    on_link: &OnLink<S>,
    texts: &mut Vec<NodeId>,
) -> NodeId {
    let (mut text, mut runs, mut links) = (String::new(), vec![], vec![]);
    runs_of(ui, inl, &mut text, &mut runs, &mut links, &TextRun::new(0));
    let t = ui.add_text(parent, text);
    ui.update_style(t, |s| {
        s.wrap = true;
        s.keep_newlines = true;
    });
    ui.set_text_runs(t, runs);
    texts.push(t);
    if !links.is_empty() {
        // Each link an action of the paragraph: "Open guide".
        let names: Vec<String> = links.iter().map(|(t, _)| format!("Open {t}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        if ui.semantics(parent).is_none() {
            ui.set_semantics(parent, Semantics::new(Role::Group));
        }
        let (f, links) = (on_link.clone(), links.clone());
        input.on_accessibility_action(ui, parent, &refs, move |s, ui, a| {
            if let Some((_, target)) = links.iter().find(|(t, _)| format!("Open {t}") == a) {
                f(s, ui, target);
            }
        });
    }
    t
}

fn block<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    b: &Block,
    on_link: &OnLink<S>,
    texts: &mut Vec<NodeId>,
) {
    match b {
        Block::Heading(level, inl) => {
            let h = ui.add_box(parent, style! { font-weight: bold; });
            let size = [28.0, 22.0, 18.0, 16.0, 14.0, 13.0][(*level as usize).clamp(1, 6) - 1];
            ui.update_style(h, |s| s.font_size = size);
            text_node(ui, input, h, inl, on_link, texts);
            let sem = ui.semantics(h).cloned();
            let mut s = Semantics::new(Role::Heading(*level));
            if let Some(old) = sem {
                s.actions = old.actions;
            }
            ui.set_semantics(h, s);
        }
        Block::Paragraph(inl) => {
            let p = ui.add_box(parent, style! { min-width: 0; });
            text_node(ui, input, p, inl, on_link, texts);
        }
        Block::Code(lang, code) => {
            let c = ui.add_box(parent, style! { padding: 10px 12px; border-radius: 8px; font-family: monospace; font-size: 13px; overflow-x: auto; min-width: 0; });
            ui.token_style(c, &[("background", Token::Raised)]);
            let t = ui.add_text(c, code.clone());
            ui.update_style(t, |s| {
                s.keep_newlines = true;
                s.wrap = false;
            });
            let mut sem = Semantics::new(Role::Region).label("Code");
            if let Some(l) = lang {
                sem.description = Some(l.clone());
            }
            ui.set_semantics(c, sem);
        }
        Block::Quote(inner) => {
            let q = ui.add_box(parent, style! { display: flex; flex-direction: column; gap: 8px; padding: 2px 0 2px 12px; border-left: 3px solid; });
            ui.token_style(
                q,
                &[
                    ("border-color", Token::Separator),
                    ("color", Token::SecondaryText),
                ],
            );
            ui.set_semantics(q, Semantics::new(Role::Group).description("Quote"));
            for b in inner {
                block(ui, input, q, b, on_link, texts);
            }
        }
        Block::List(start, items) => {
            let l = ui.add_box(
                parent,
                style! { display: flex; flex-direction: column; gap: 4px; },
            );
            ui.set_semantics(l, Semantics::new(Role::List));
            let n = items.len();
            for (k, item) in items.iter().enumerate() {
                let row = ui.add_box(l, style! { display: flex; flex-direction: row; gap: 8px; align-items: flex-start; });
                let mut sem = Semantics::new(Role::ListItem);
                sem.position = Some((k + 1, n));
                if let Some(done) = item.task {
                    sem.checked = Some(done);
                }
                ui.set_semantics(row, sem);
                // Its marker: drawn, not read.
                let mark = ui.add_box(row, style! { flex-shrink: 0; min-width: 14px; });
                let glyph = match (item.task, start) {
                    (Some(true), _) => "☑".to_owned(),
                    (Some(false), _) => "☐".to_owned(),
                    (None, Some(first)) => format!("{}.", first + k as u64),
                    (None, None) => "•".to_owned(),
                };
                ui.add_text(mark, glyph);
                ui.set_semantics(mark, Semantics::new(Role::Generic).hidden());
                let body = ui.add_box(row, style! { display: flex; flex-direction: column; gap: 6px; flex-grow: 1; min-width: 0; });
                for b in &item.blocks {
                    block(ui, input, body, b, on_link, texts);
                }
            }
        }
        Block::Rule => {
            let r = ui.add_box(parent, style! { height: 1px; align-self: stretch; });
            ui.token_style(r, &[("background", Token::Separator)]);
            ui.set_semantics(r, Semantics::new(Role::Separator));
        }
        Block::Table(head, align, rows) => {
            let cols = head.len().max(1);
            let t = ui.add_box(
                parent,
                style! { display: grid; border: 1px solid; border-radius: 6px; overflow: hidden; },
            );
            crate::css::apply(
                ui.style_mut(t),
                "grid-template-columns",
                &format!("repeat({cols}, auto)"),
            );
            ui.token_style(t, &[("border-color", Token::Border)]);
            let mut sem = Semantics::new(Role::Table);
            sem.row_index = Some((0, rows.len() + 1));
            sem.col_index = Some((0, cols));
            ui.set_semantics(t, sem);
            let all = std::iter::once((true, head)).chain(rows.iter().map(|r| (false, r)));
            for (r, (is_head, cells)) in all.enumerate() {
                for (k, cell) in cells.iter().enumerate() {
                    let c = ui.add_box(t, style! { padding: 6px 10px; min-width: 0; });
                    if is_head {
                        ui.update_style(c, |s| s.font_weight = FontWeight::Bold);
                        ui.token_style(c, &[("background", Token::Raised)]);
                    }
                    if let Some(Some(a)) = align.get(k) {
                        let a = *a;
                        ui.update_style(c, |s| s.text_align = a);
                    }
                    text_node(ui, input, c, cell, on_link, texts);
                    let mut s = Semantics::new(if is_head {
                        Role::ColumnHeader
                    } else {
                        Role::Cell
                    });
                    s.row_index = Some((r + 1, rows.len() + 1));
                    s.col_index = Some((k + 1, cols));
                    ui.set_semantics(c, s);
                }
            }
        }
        Block::Image(alt, src) => {
            let i = ui.add_box(
                parent,
                style! { padding: 8px; border-radius: 6px; font-style: italic; },
            );
            ui.token_style(
                i,
                &[
                    ("background", Token::Raised),
                    ("color", Token::SecondaryText),
                ],
            );
            ui.add_text(i, alt.clone());
            ui.set_semantics(
                i,
                Semantics::new(Role::Image)
                    .label(alt.clone())
                    .description(src.clone()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn inlines_nest_and_escape() {
        assert_eq!(
            inlines("a **b *c*** `d*e` [f](g) ~~h~~ \\*i\\* snake_case_name"),
            vec![
                t("a "),
                Inline::Strong(vec![t("b "), Inline::Emphasis(vec![t("c")])]),
                t(" "),
                Inline::Code("d*e".into()),
                t(" "),
                Inline::Link("g".into(), vec![t("f")]),
                t(" "),
                Inline::Strike(vec![t("h")]),
                t(" *i* snake_case_name"),
            ]
        );
        assert_eq!(inlines("2 * 3 * 4"), vec![t("2 * 3 * 4")]);
        assert_eq!(
            inlines("line  \nnext"),
            vec![t("line"), Inline::Break, t("next")]
        );
        assert_eq!(
            inlines("see <https://x.org>"),
            vec![
                t("see "),
                Inline::Link("https://x.org".into(), vec![t("https://x.org")])
            ]
        );
    }

    #[test]
    fn blocks_read_as_commonmark_and_gfm() {
        let doc = parse(
            "Title\n=====\n\npara one\ncontinues\n\n> quoted\n> more\n\n```rust\nfn x() {}\n```\n\n1. one\n2. two\n   - nested\n\n- [x] done\n- [ ] todo\n\n| a | b |\n|:--|--:|\n| 1 | 2 |\n\n---\n\n![cat](cat.png)\n",
        );
        assert_eq!(doc[0], Block::Heading(1, vec![t("Title")]));
        assert_eq!(doc[1], Block::Paragraph(vec![t("para one continues")]));
        assert!(matches!(&doc[2], Block::Quote(q) if q.len() == 1));
        assert_eq!(doc[3], Block::Code(Some("rust".into()), "fn x() {}".into()));
        let Block::List(Some(1), items) = &doc[4] else {
            panic!("{:?}", doc[4])
        };
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[1].blocks[1], Block::List(None, n) if n.len() == 1));
        let Block::List(None, tasks) = &doc[5] else {
            panic!()
        };
        assert_eq!((tasks[0].task, tasks[1].task), (Some(true), Some(false)));
        let Block::Table(head, align, rows) = &doc[6] else {
            panic!("{:?}", doc[6])
        };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(align[1], Some(crate::TextAlign::End));
        assert_eq!(doc[7], Block::Rule);
        assert_eq!(doc[8], Block::Image("cat".into(), "cat.png".into()));
    }
}
