//! Expressions in a template, as JavaScript writes them (the part a UI
//! needs): literals, names and paths (`item.title`, `rows[i]`),
//! arithmetic, comparison, `&&` `||` `!`, `a ? b : c`, lists, and the
//! methods text and lists have (`.length`, `.toUpperCase()`, `.toFixed(2)`,
//! `.includes(x)`, `.join(", ")`…). Handlers are statements: a call
//! (`save()`), an assignment (`count = count + 1`, `n += 1`, `n++`), an
//! arrow (`() => remove(item.id)`), several by `;`.

use super::value::{Model, Value};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Lit(Value),
    Name(String),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Unary(char, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    List(Vec<Expr>),
    /// `...list` inside a list: its items, in place.
    Spread(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stmt {
    /// A call: of a built-in, or of the model's action.
    Call(String, Vec<Expr>),
    /// `place = value`, or with `op` (`+=`).
    Assign(Expr, Option<&'static str>, Expr),
    Seq(Vec<Stmt>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
}

const OPS: [&str; 34] = [
    "...", "===", "!==", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "++",
    "--", "??", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "(", ")", "[", "]", ".", ",",
    "=",
];

fn tokens(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = vec![];
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == ';' {
            out.push(Tok::Op(";"));
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '_')
            {
                i += 1;
            }
            let s: String = chars[start..i].iter().filter(|&&c| c != '_').collect();
            out.push(Tok::Num(
                s.parse().map_err(|_| format!("`{s}` is not a number"))?,
            ));
        } else if c == '"' || c == '\'' || c == '`' {
            let q = c;
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    s.push(match chars[i] {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            if i >= chars.len() {
                return Err("a string is not closed".into());
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
        } else {
            let rest: String = chars[i..chars.len().min(i + 3)].iter().collect();
            let op = OPS
                .iter()
                .find(|o| rest.starts_with(**o))
                .ok_or_else(|| format!("`{c}` is not understood"))?;
            out.push(Tok::Op(op));
            i += op.chars().count();
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn is(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }

    fn eat(&mut self, op: &str) -> bool {
        if self.is(op) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(format!("expected `{op}`"))
        }
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let c = self.binary(0)?;
        if self.eat("?") {
            let a = self.expr()?;
            self.expect(":")?;
            let b = self.expr()?;
            return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, min: u8) -> Result<Expr, String> {
        let mut left = self.unary()?;
        while let Some(Tok::Op(op)) = self.peek().cloned() {
            let prec = match op {
                "??" => 1,
                "||" => 2,
                "&&" => 3,
                "==" | "!=" | "===" | "!==" => 4,
                "<" | ">" | "<=" | ">=" => 5,
                "+" | "-" => 6,
                "*" | "/" | "%" => 7,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.at += 1;
            let right = self.binary(prec + 1)?;
            let op = match op {
                "===" => "==",
                "!==" => "!=",
                o => o,
            };
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            return Ok(Expr::Unary('!', Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Ok(Expr::Unary('-', Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn args(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = vec![];
        if !self.eat(")") {
            loop {
                args.push(self.expr()?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(args)
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        loop {
            if self.eat(".") {
                let Some(Tok::Ident(name)) = self.peek().cloned() else {
                    return Err("expected a name after `.`".into());
                };
                self.at += 1;
                if self.eat("(") {
                    e = Expr::Method(Box::new(e), name, self.args()?);
                } else {
                    e = Expr::Field(Box::new(e), name);
                }
            } else if self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.at += 1;
                Ok(Expr::Lit(Value::Num(n)))
            }
            Some(Tok::Str(s)) => {
                self.at += 1;
                Ok(Expr::Lit(Value::Str(s)))
            }
            Some(Tok::Ident(name)) => {
                self.at += 1;
                match name.as_str() {
                    "true" => return Ok(Expr::Lit(Value::Bool(true))),
                    "false" => return Ok(Expr::Lit(Value::Bool(false))),
                    "null" | "undefined" => return Ok(Expr::Lit(Value::Null)),
                    _ => {}
                }
                if self.eat("(") {
                    return Ok(Expr::Call(name, self.args()?));
                }
                Ok(Expr::Name(name))
            }
            Some(Tok::Op("(")) => {
                self.at += 1;
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Some(Tok::Op("[")) => {
                self.at += 1;
                let mut items = vec![];
                if !self.eat("]") {
                    loop {
                        if self.eat("...") {
                            items.push(Expr::Spread(Box::new(self.expr()?)));
                        } else {
                            items.push(self.expr()?);
                        }
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Expr::List(items))
            }
            Some(t) => Err(format!("`{t:?}` cannot begin a value")),
            None => Err("a value is missing".into()),
        }
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        // `() => …` and `(e) => …`: what follows the arrow.
        let save = self.at;
        if self.eat("(") {
            while !self.is(")") && self.peek().is_some() {
                self.at += 1;
            }
            if self.eat(")") && self.eat("=>") {
                return self.stmts();
            }
            self.at = save;
        }
        if matches!(self.peek(), Some(Tok::Ident(_)))
            && matches!(self.toks.get(self.at + 1), Some(Tok::Op("=>")))
        {
            self.at += 2;
            return self.stmts();
        }
        let target = self.expr()?;
        for (op, with) in [
            ("=", None),
            ("+=", Some("+")),
            ("-=", Some("-")),
            ("*=", Some("*")),
            ("/=", Some("/")),
        ] {
            if self.eat(op) {
                let value = self.expr()?;
                return Ok(Stmt::Assign(target, with, value));
            }
        }
        if self.eat("++") {
            return Ok(Stmt::Assign(target, Some("+"), Expr::Lit(Value::Num(1.0))));
        }
        if self.eat("--") {
            return Ok(Stmt::Assign(target, Some("-"), Expr::Lit(Value::Num(1.0))));
        }
        match target {
            Expr::Call(name, args) => Ok(Stmt::Call(name, args)),
            // A bare name: its action, called.
            Expr::Name(name) => Ok(Stmt::Call(name, vec![])),
            other => Err(format!("`{other:?}` does nothing as a handler")),
        }
    }

    fn stmts(&mut self) -> Result<Stmt, String> {
        let mut all = vec![self.stmt()?];
        while self.eat(";") {
            if self.peek().is_none() {
                break;
            }
            all.push(self.stmt()?);
        }
        Ok(if all.len() == 1 {
            all.pop().unwrap()
        } else {
            Stmt::Seq(all)
        })
    }
}

/// An expression from its text.
pub(crate) fn parse_expr(src: &str) -> Result<Expr, String> {
    let mut p = Parser {
        toks: tokens(src)?,
        at: 0,
    };
    let e = p.expr()?;
    if p.at != p.toks.len() {
        return Err(format!("`{src}` has more after its value"));
    }
    Ok(e)
}

/// A handler's statements from their text (an arrow's body unwrapped, and
/// braces round a body).
pub(crate) fn parse_stmt(src: &str) -> Result<Stmt, String> {
    let src = src.trim();
    // `() => { a(); b() }`
    let src = match src.find("=>") {
        Some(i) if src[i + 2..].trim_start().starts_with('{') && src.ends_with('}') => {
            let body = src[i + 2..].trim();
            format!("{}=> {}", &src[..i], &body[1..body.len() - 1])
        }
        _ => src.to_owned(),
    };
    let mut p = Parser {
        toks: tokens(&src)?,
        at: 0,
    };
    let s = p.stmts()?;
    if p.at != p.toks.len() {
        return Err(format!("`{src}` has more after its statement"));
    }
    Ok(s)
}

/// Where names are looked up: the template's own (an `{#each}`'s item, a
/// component's props), innermost last, then the model's fields.
pub(crate) struct Scope<'a> {
    pub locals: &'a [(String, Value)],
    pub model: &'a dyn Model,
}

impl Scope<'_> {
    fn name(&self, n: &str) -> Value {
        match self.locals.iter().rev().find(|(k, _)| k == n) {
            Some((_, v)) => v.clone(),
            None => self.model.get(n),
        }
    }
}

fn number(v: f64) -> Value {
    Value::Num(v)
}

pub(crate) fn eval(e: &Expr, s: &Scope) -> Value {
    match e {
        Expr::Lit(v) => v.clone(),
        Expr::Name(n) => s.name(n),
        Expr::Field(o, f) => eval(o, s).field(f),
        Expr::Index(o, i) => eval(o, s).index(&eval(i, s)),
        Expr::List(items) => {
            let mut out = vec![];
            for i in items {
                match i {
                    Expr::Spread(l) => out.extend(eval(l, s).items()),
                    i => out.push(eval(i, s)),
                }
            }
            Value::List(out)
        }
        Expr::Spread(l) => eval(l, s),
        Expr::Unary('!', a) => Value::Bool(!eval(a, s).truthy()),
        Expr::Unary(_, a) => number(-eval(a, s).num()),
        Expr::Cond(c, a, b) => {
            if eval(c, s).truthy() {
                eval(a, s)
            } else {
                eval(b, s)
            }
        }
        Expr::Binary("&&", a, b) => {
            let a = eval(a, s);
            if a.truthy() {
                eval(b, s)
            } else {
                a
            }
        }
        Expr::Binary("||", a, b) => {
            let a = eval(a, s);
            if a.truthy() {
                a
            } else {
                eval(b, s)
            }
        }
        Expr::Binary("??", a, b) => {
            let a = eval(a, s);
            if a == Value::Null {
                eval(b, s)
            } else {
                a
            }
        }
        Expr::Binary(op, a, b) => binary(op, eval(a, s), eval(b, s)),
        Expr::Call(name, args) => {
            let args: Vec<Value> = args.iter().map(|a| eval(a, s)).collect();
            builtin(name, &args)
        }
        Expr::Method(o, name, args) => {
            let o = eval(o, s);
            let args: Vec<Value> = args.iter().map(|a| eval(a, s)).collect();
            method(&o, name, &args)
        }
    }
}

fn binary(op: &str, a: Value, b: Value) -> Value {
    let both_num = matches!(
        (&a, &b),
        (
            Value::Num(_) | Value::Bool(_),
            Value::Num(_) | Value::Bool(_)
        )
    );
    match op {
        "+" if both_num => number(a.num() + b.num()),
        "+" => Value::Str(format!("{a}{b}")),
        "-" => number(a.num() - b.num()),
        "*" => number(a.num() * b.num()),
        "/" => number(a.num() / b.num()),
        "%" => number(a.num() % b.num()),
        "==" => Value::Bool(loose_eq(&a, &b)),
        "!=" => Value::Bool(!loose_eq(&a, &b)),
        "<" | ">" | "<=" | ">=" => {
            let ord = match (&a, &b) {
                (Value::Str(x), Value::Str(y)) => x.partial_cmp(y),
                _ => a.num().partial_cmp(&b.num()),
            };
            Value::Bool(ord.is_some_and(|o| match op {
                "<" => o.is_lt(),
                ">" => o.is_gt(),
                "<=" => o.is_le(),
                _ => o.is_ge(),
            }))
        }
        _ => Value::Null,
    }
}

fn loose_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Num(_), Value::Str(_)) | (Value::Str(_), Value::Num(_)) => a.num() == b.num(),
        (Value::Bool(_), Value::Num(_)) | (Value::Num(_), Value::Bool(_)) => a.num() == b.num(),
        _ => a == b,
    }
}

/// The functions a template can call: those of `Math`, and a few of its
/// own.
fn builtin(name: &str, a: &[Value]) -> Value {
    let n = |i: usize| a.get(i).map_or(f64::NAN, Value::num);
    match name {
        "len" => number(match a.first() {
            Some(Value::List(l)) => l.len() as f64,
            Some(Value::Str(s)) => s.chars().count() as f64,
            Some(Value::Map(m)) => m.len() as f64,
            _ => 0.0,
        }),
        "round" => number(n(0).round()),
        "floor" => number(n(0).floor()),
        "ceil" => number(n(0).ceil()),
        "abs" => number(n(0).abs()),
        "min" => number(a.iter().map(Value::num).fold(f64::INFINITY, f64::min)),
        "max" => number(a.iter().map(Value::num).fold(f64::NEG_INFINITY, f64::max)),
        "String" => Value::Str(a.first().map(|v| v.to_string()).unwrap_or_default()),
        "Number" => number(n(0)),
        "Boolean" => Value::Bool(a.first().is_some_and(Value::truthy)),
        "plural" => {
            // `plural(n, "item", "items")`
            let w = if n(0) == 1.0 { a.get(1) } else { a.get(2) };
            Value::Str(format!(
                "{} {}",
                a.first().cloned().unwrap_or_default(),
                w.cloned().unwrap_or_default()
            ))
        }
        _ => Value::Null,
    }
}

fn method(o: &Value, name: &str, a: &[Value]) -> Value {
    let arg = |i: usize| a.get(i).cloned().unwrap_or_default();
    match (o, name) {
        (Value::Str(s), "toUpperCase") => Value::Str(s.to_uppercase()),
        (Value::Str(s), "toLowerCase") => Value::Str(s.to_lowercase()),
        (Value::Str(s), "trim") => Value::Str(s.trim().to_owned()),
        (Value::Str(s), "includes") => Value::Bool(s.contains(&arg(0).to_string())),
        (Value::Str(s), "startsWith") => Value::Bool(s.starts_with(&arg(0).to_string())),
        (Value::Str(s), "endsWith") => Value::Bool(s.ends_with(&arg(0).to_string())),
        (Value::Str(s), "slice") => {
            let c: Vec<char> = s.chars().collect();
            let (from, to) = slice_range(c.len(), a);
            Value::Str(c[from..to].iter().collect())
        }
        (Value::Str(s), "split") => Value::List(
            s.split(arg(0).to_string().as_str())
                .map(|p| Value::Str(p.to_owned()))
                .collect(),
        ),
        (Value::List(l), "includes") => Value::Bool(l.contains(&arg(0))),
        (Value::List(l), "join") => Value::Str(
            l.iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(&if a.is_empty() {
                    ",".into()
                } else {
                    arg(0).to_string()
                }),
        ),
        (Value::List(l), "slice") => {
            let (from, to) = slice_range(l.len(), a);
            Value::List(l[from..to].to_vec())
        }
        (Value::List(l), "indexOf") => number(
            l.iter()
                .position(|v| *v == arg(0))
                .map_or(-1.0, |i| i as f64),
        ),
        (Value::List(l), "reverse") => Value::List(l.iter().rev().cloned().collect()),
        (_, "toFixed") => Value::Str(format!("{:.*}", arg(0).num().max(0.0) as usize, o.num())),
        (_, "toString") => Value::Str(o.to_string()),
        _ => Value::Null,
    }
}

fn slice_range(len: usize, a: &[Value]) -> (usize, usize) {
    let at = |v: Option<&Value>, d: usize| -> usize {
        match v {
            None => d,
            Some(v) => {
                let n = v.num() as isize;
                if n < 0 {
                    (len as isize + n).max(0) as usize
                } else {
                    (n as usize).min(len)
                }
            }
        }
    };
    let from = at(a.first(), 0);
    (from, at(a.get(1), len).max(from))
}

/// The place an assignment writes: a model field, and the path inside it.
fn place(e: &Expr, s: &Scope, path: &mut Vec<Value>) -> Option<String> {
    match e {
        Expr::Name(n) => Some(n.clone()),
        Expr::Field(o, f) => {
            let root = place(o, s, path)?;
            path.push(Value::Str(f.clone()));
            Some(root)
        }
        Expr::Index(o, i) => {
            let root = place(o, s, path)?;
            path.push(eval(i, s));
            Some(root)
        }
        _ => None,
    }
}

/// Runs a handler on the model; `locals` are the names the template had
/// where the handler is (an `{#each}`'s item). Returns why it could not, if
/// it could not.
pub(crate) fn exec<M: Model + ?Sized>(
    st: &Stmt,
    model: &mut M,
    locals: &[(String, Value)],
) -> Result<(), String> {
    match st {
        Stmt::Seq(all) => {
            for s in all {
                exec(s, model, locals)?;
            }
            Ok(())
        }
        Stmt::Call(name, args) => {
            let args: Vec<Value> = {
                let scope = Scope {
                    locals,
                    model: &as_dyn(model),
                };
                args.iter().map(|a| eval(a, &scope)).collect()
            };
            model.call(name, &args);
            Ok(())
        }
        Stmt::Assign(target, op, value) => {
            let (root, path, new) = {
                let scope = Scope {
                    locals,
                    model: &as_dyn(model),
                };
                let mut path = vec![];
                let root = place(target, &scope, &mut path)
                    .ok_or_else(|| format!("`{target:?}` cannot be assigned to"))?;
                if locals.iter().any(|(k, _)| *k == root) {
                    return Err(format!(
                        "`{root}` is the template's own: assign to the state's"
                    ));
                }
                let mut new = eval(value, &scope);
                if let Some(op) = op {
                    new = binary(op, eval(target, &scope), new);
                }
                (root, path, new)
            };
            let mut whole = model.get(&root);
            whole.set_in(&path, new);
            model.set(&root, whole);
            Ok(())
        }
    }
}

/// A model, read through `dyn` (for a scope over a model of any type).
struct AsDyn<'a, M: ?Sized>(&'a M);

impl<M: Model + ?Sized> Model for AsDyn<'_, M> {
    fn get(&self, name: &str) -> Value {
        self.0.get(name)
    }
}

fn as_dyn<M: Model + ?Sized>(m: &M) -> AsDyn<'_, M> {
    AsDyn(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn model() -> BTreeMap<String, Value> {
        let mut m = BTreeMap::new();
        m.insert("count".into(), Value::Num(3.0));
        m.insert("name".into(), Value::Str("ada".into()));
        m.insert(
            "items".into(),
            Value::List(vec![
                Value::map([("title", Value::from("a")), ("done", Value::Bool(true))]),
                Value::map([("title", Value::from("b")), ("done", Value::Bool(false))]),
            ]),
        );
        m
    }

    fn ev(src: &str) -> Value {
        let m = model();
        eval(
            &parse_expr(src).unwrap(),
            &Scope {
                locals: &[],
                model: &m,
            },
        )
    }

    #[test]
    fn expressions_read_as_javascript_does() {
        assert_eq!(ev("count * 2 + 1"), Value::Num(7.0));
        assert_eq!(ev("'n: ' + count"), Value::Str("n: 3".into()));
        assert_eq!(ev("count > 2 && name === 'ada'"), Value::Bool(true));
        assert_eq!(ev("items[1].title.toUpperCase()"), Value::Str("B".into()));
        assert_eq!(ev("items.length"), Value::Num(2.0));
        assert_eq!(
            ev("!items[0].done ? 'open' : 'closed'"),
            Value::Str("closed".into())
        );
        assert_eq!(ev("(count / 4).toFixed(2)"), Value::Str("0.75".into()));
        assert_eq!(ev("missing ?? 'none'"), Value::Str("none".into()));
        assert_eq!(ev("[1, 2, 3].join('-')"), Value::Str("1-2-3".into()));
        assert_eq!(
            ev("plural(count, 'item', 'items')"),
            Value::Str("3 items".into())
        );
        assert!(parse_expr("count +").is_err());
        assert!(parse_expr("'open").is_err());
    }

    #[test]
    fn handlers_assign_and_call() {
        let mut m = model();
        exec(&parse_stmt("count += 2").unwrap(), &mut m, &[]).unwrap();
        exec(&parse_stmt("count++").unwrap(), &mut m, &[]).unwrap();
        assert_eq!(m.get("count"), Some(&Value::Num(6.0)));
        let locals = vec![("i".to_owned(), Value::Num(1.0))];
        exec(
            &parse_stmt("() => { items[i].done = true; name = 'x' }").unwrap(),
            &mut m,
            &locals,
        )
        .unwrap();
        assert_eq!(m["items"].items()[1].field("done"), Value::Bool(true));
        assert_eq!(m["name"], Value::Str("x".into()));
        assert!(exec(&parse_stmt("i = 2").unwrap(), &mut m, &locals).is_err());
    }
}
