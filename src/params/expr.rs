//! The expression language: the geometry nodes' formulas (same operators,
//! precedence and function names), over parameters instead of points, in
//! `f64`.

use super::value::ParamValue;

/// How deep an expression may nest: past any written by hand, and well
/// within the stack a thread or a browser gives.
const MAX_DEPTH: usize = 64;
/// How many joining operators one may have: a run of them is as deep a tree
/// to walk as brackets are.
const MAX_CHAIN: usize = 256;

/// Names an expression gives a meaning of its own, which a parameter
/// therefore cannot take.
pub(crate) const RESERVED: [&str; 6] = ["time", "pi", "tau", "e", "true", "false"];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    /// A name, dots included: `box.width.x`.
    Name(String),
    Op(&'static str),
}

/// The index a component's name stands for.
pub(crate) fn component_index(name: &str) -> Option<usize> {
    Some(match name {
        "x" | "r" => 0,
        "y" | "g" => 1,
        "z" | "b" => 2,
        "w" => 3,
        _ => return None,
    })
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    const OPS: [&str; 21] = [
        "<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "^", "(", ")", ",", "?", ":",
        "<", ">", "!", ".",
    ];
    let b = src.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_digit());
    let start_of_name = |i: usize| {
        b.get(i)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        if b[i].is_ascii_whitespace() {
            i += 1;
        } else if digit(i) || (b[i] == b'.' && digit(i + 1)) {
            while digit(i) || b.get(i) == Some(&b'.') {
                i += 1;
            }
            if matches!(b.get(i), Some(b'e' | b'E'))
                && (digit(i + 1) || (matches!(b.get(i + 1), Some(b'-' | b'+')) && digit(i + 2)))
            {
                i += 2;
                while digit(i) {
                    i += 1;
                }
            }
            let n = src[start..i]
                .parse()
                .map_err(|_| format!("bad number {:?} at {start}", &src[start..i]))?;
            out.push((Tok::Num(n), start));
        } else if start_of_name(i) {
            loop {
                while b
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    i += 1;
                }
                if b.get(i) == Some(&b'.') && start_of_name(i + 1) {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push((Tok::Name(src[start..i].to_string()), start));
        } else if let Some(op) = OPS.iter().find(|o| b[i..].starts_with(o.as_bytes())) {
            i += op.len();
            out.push((Tok::Op(op), start));
        } else {
            let c = src[i..].chars().next().unwrap_or('?');
            return Err(format!("unexpected {c:?} at {i}"));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Le,
    Ge,
    Eq,
    Ne,
    Lt,
    Gt,
}

#[derive(Debug, Clone, Copy)]
enum Func {
    Map(fn(f64) -> f64),
    Map2(fn(f64, f64) -> f64),
    Clamp,
    Mix,
    Step,
    Smoothstep,
    Length,
    Normalize,
    Dot,
    Cross,
    Distance,
    Vec,
    Rgb,
    Euler,
    Noise,
    Rand,
    Wiggle,
}

#[derive(Debug, Clone)]
enum Node {
    Const(ParamValue),
    Time,
    /// A parameter by its index in [`Expr::refs`].
    Ref(usize),
    /// Another parameter's value at another time.
    At(usize, Box<Node>),
    Component(Box<Node>, usize),
    Neg(Box<Node>),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    If(Box<Node>, Box<Node>, Box<Node>),
    Binary(Bin, Box<Node>, Box<Node>),
    Call(Func, Vec<Node>),
}

impl Node {
    fn height(&self) -> usize {
        1 + match self {
            Node::Const(_) | Node::Time | Node::Ref(_) => 0,
            Node::At(_, a) | Node::Component(a, _) | Node::Neg(a) | Node::Not(a) => a.height(),
            Node::And(a, b) | Node::Or(a, b) | Node::Binary(_, a, b) => a.height().max(b.height()),
            Node::If(a, b, c) => a.height().max(b.height()).max(c.height()),
            Node::Call(_, args) => args.iter().map(Node::height).max().unwrap_or(0),
        }
    }
}

/// A parsed expression. Names are resolved by who evaluates it, since a
/// parameter may be defined after the expression that reads it.
#[derive(Debug, Clone)]
pub(crate) struct Expr {
    root: Node,
    /// Every name read, once each, dots included.
    pub refs: Vec<String>,
    /// How many calls deep evaluating it goes.
    pub height: usize,
}

/// What an expression reads: `refs[i]` at `time`.
pub(crate) type Read<'a> = dyn FnMut(usize, f64) -> Result<ParamValue, String> + 'a;

impl Expr {
    pub fn parse(src: &str) -> Result<Expr, String> {
        let mut p = Parser {
            toks: lex(src)?,
            at: 0,
            end: src.len(),
            depth: 0,
            chain: 0,
            refs: Vec::new(),
        };
        let root = p.expr()?;
        if p.at < p.toks.len() {
            return Err(format!("unexpected {} at {}", p.shown(), p.pos()));
        }
        Ok(Expr {
            height: root.height(),
            root,
            refs: p.refs,
        })
    }

    pub fn eval(&self, time: f64, read: &mut Read) -> Result<ParamValue, String> {
        eval(&self.root, time, read)
    }
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
    end: usize,
    depth: usize,
    chain: usize,
    refs: Vec<String>,
}

type R = Result<Node, String>;

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|t| &t.0)
    }
    fn pos(&self) -> usize {
        self.toks.get(self.at).map_or(self.end, |t| t.1)
    }
    fn shown(&self) -> String {
        match self.peek() {
            None => "end".into(),
            Some(Tok::Num(n)) => n.to_string(),
            Some(Tok::Name(n)) => format!("{n:?}"),
            Some(Tok::Op(o)) => format!("{o:?}"),
        }
    }
    fn eat(&mut self, op: &str) -> bool {
        let yes = matches!(self.peek(), Some(Tok::Op(o)) if *o == op);
        self.at += yes as usize;
        yes
    }
    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(format!("expected {op:?} at {}", self.pos()))
        }
    }
    /// Counts nesting, wherever the grammar goes round again.
    fn deeper(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.depth >= MAX_DEPTH {
            return Err(format!("nested too deeply at {}", self.pos()));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn expr(&mut self) -> R {
        self.deeper(|p| {
            let c = p.or()?;
            if !p.eat("?") {
                return Ok(c);
            }
            let a = p.expr()?;
            p.expect(":")?;
            Ok(Node::If(c.into(), a.into(), p.expr()?.into()))
        })
    }
    /// A left-associative run of `next`, joined by the operators `op` takes.
    #[allow(clippy::type_complexity)]
    fn run(
        &mut self,
        next: fn(&mut Self) -> R,
        op: fn(&mut Self) -> Option<fn(Box<Node>, Box<Node>) -> Node>,
    ) -> R {
        let mut a = next(self)?;
        while let Some(join) = op(self) {
            self.chain += 1;
            if self.chain > MAX_CHAIN {
                return Err(format!(
                    "more than {MAX_CHAIN} operators, at {}",
                    self.pos()
                ));
            }
            a = join(a.into(), next(self)?.into());
        }
        Ok(a)
    }
    fn or(&mut self) -> R {
        self.run(Self::and, |p| p.eat("||").then_some(Node::Or as _))
    }
    fn and(&mut self) -> R {
        self.run(Self::compare, |p| p.eat("&&").then_some(Node::And as _))
    }
    fn compare(&mut self) -> R {
        let a = self.add()?;
        for (op, c) in [
            ("<=", Bin::Le),
            (">=", Bin::Ge),
            ("==", Bin::Eq),
            ("!=", Bin::Ne),
            ("<", Bin::Lt),
            (">", Bin::Gt),
        ] {
            if self.eat(op) {
                return Ok(Node::Binary(c, a.into(), self.add()?.into()));
            }
        }
        Ok(a)
    }
    fn add(&mut self) -> R {
        self.run(Self::mul, |p| {
            if p.eat("+") {
                Some(|a, b| Node::Binary(Bin::Add, a, b))
            } else if p.eat("-") {
                Some(|a, b| Node::Binary(Bin::Sub, a, b))
            } else {
                None
            }
        })
    }
    fn mul(&mut self) -> R {
        self.run(Self::unary, |p| {
            if p.eat("*") {
                Some(|a, b| Node::Binary(Bin::Mul, a, b))
            } else if p.eat("/") {
                Some(|a, b| Node::Binary(Bin::Div, a, b))
            } else if p.eat("%") {
                Some(|a, b| Node::Binary(Bin::Mod, a, b))
            } else {
                None
            }
        })
    }
    fn unary(&mut self) -> R {
        self.deeper(|p| {
            if p.eat("-") {
                return Ok(Node::Neg(p.unary()?.into()));
            }
            if p.eat("!") {
                return Ok(Node::Not(p.unary()?.into()));
            }
            if p.eat("+") {
                return p.unary();
            }
            let base = p.postfix()?;
            if p.eat("^") {
                return Ok(Node::Binary(Bin::Pow, base.into(), p.unary()?.into()));
            }
            Ok(base)
        })
    }
    fn postfix(&mut self) -> R {
        let v = self.primary()?;
        if !self.eat(".") {
            return Ok(v);
        }
        let at = self.pos();
        if let Some(Tok::Name(c)) = self.peek()
            && let Some(i) = component_index(c)
        {
            self.at += 1;
            return Ok(Node::Component(v.into(), i));
        }
        Err(format!(
            "expected a component (x, y, z, w, r, g or b) at {at}"
        ))
    }
    fn args(&mut self) -> Result<Vec<Node>, String> {
        let mut out = Vec::new();
        if self.eat(")") {
            return Ok(out);
        }
        loop {
            out.push(self.expr()?);
            if self.eat(")") {
                return Ok(out);
            }
            self.expect(",")?;
        }
    }
    fn reference(&mut self, name: String) -> usize {
        self.refs
            .iter()
            .position(|r| *r == name)
            .unwrap_or_else(|| {
                self.refs.push(name);
                self.refs.len() - 1
            })
    }
    fn primary(&mut self) -> R {
        let at = self.pos();
        let Some((tok, _)) = self.toks.get(self.at).cloned() else {
            return Err("the expression ends early".into());
        };
        self.at += 1;
        match tok {
            Tok::Num(n) => Ok(Node::Const(n.into())),
            Tok::Op("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Name(name) if self.eat("(") => {
                if name == "value_at" {
                    let Some(Tok::Name(of)) = self.peek().cloned() else {
                        return Err(format!(
                            "value_at takes a parameter's name first, at {}",
                            self.pos()
                        ));
                    };
                    self.at += 1;
                    self.expect(",")?;
                    let t = self.expr()?;
                    self.expect(")")?;
                    return Ok(Node::At(self.reference(of), t.into()));
                }
                let args = self.args()?;
                call(&name, args).map_err(|e| format!("{e} at {at}"))
            }
            Tok::Name(name) => Ok(match name.as_str() {
                "time" => Node::Time,
                "pi" => Node::Const(std::f64::consts::PI.into()),
                "tau" => Node::Const(std::f64::consts::TAU.into()),
                "e" => Node::Const(std::f64::consts::E.into()),
                "true" => Node::Const(true.into()),
                "false" => Node::Const(false.into()),
                _ => Node::Ref(self.reference(name)),
            }),
            Tok::Op(op) => Err(format!("unexpected {op:?} at {at}")),
        }
    }
}

fn call(name: &str, args: Vec<Node>) -> R {
    // Each function, with the fewest and most arguments it takes.
    let (f, least, most) = match name {
        "sin" => (Func::Map(f64::sin), 1, 1),
        "cos" => (Func::Map(f64::cos), 1, 1),
        "tan" => (Func::Map(f64::tan), 1, 1),
        "asin" => (Func::Map(f64::asin), 1, 1),
        "acos" => (Func::Map(f64::acos), 1, 1),
        "atan" => (Func::Map(f64::atan), 1, 1),
        "sqrt" => (Func::Map(f64::sqrt), 1, 1),
        "abs" => (Func::Map(f64::abs), 1, 1),
        "floor" => (Func::Map(f64::floor), 1, 1),
        "ceil" => (Func::Map(f64::ceil), 1, 1),
        "round" => (Func::Map(f64::round), 1, 1),
        "fract" => (Func::Map(|x| x - x.floor()), 1, 1),
        "exp" => (Func::Map(f64::exp), 1, 1),
        "log" => (Func::Map(f64::ln), 1, 1),
        "sign" => (Func::Map(sign), 1, 1),
        "radians" => (Func::Map(f64::to_radians), 1, 1),
        "degrees" => (Func::Map(f64::to_degrees), 1, 1),
        "pow" => (Func::Map2(f64::powf), 2, 2),
        "min" => (Func::Map2(f64::min), 2, 2),
        "max" => (Func::Map2(f64::max), 2, 2),
        "mod" => (Func::Map2(modulo), 2, 2),
        "atan2" => (Func::Map2(f64::atan2), 2, 2),
        "clamp" => (Func::Clamp, 3, 3),
        "mix" | "lerp" => (Func::Mix, 3, 3),
        "step" => (Func::Step, 2, 2),
        "smoothstep" => (Func::Smoothstep, 3, 3),
        "length" => (Func::Length, 1, 1),
        "normalize" => (Func::Normalize, 1, 1),
        "dot" => (Func::Dot, 2, 2),
        "cross" => (Func::Cross, 2, 2),
        "distance" => (Func::Distance, 2, 2),
        "vec" | "vector" => (Func::Vec, 3, 3),
        "rgb" => (Func::Rgb, 3, 3),
        "euler" => (Func::Euler, 3, 3),
        "noise" => (Func::Noise, 1, 2),
        "rand" => (Func::Rand, 1, 1),
        "wiggle" => (Func::Wiggle, 2, 3),
        other => return Err(format!("unknown function {other:?}")),
    };
    if args.len() < least || args.len() > most {
        let takes = if least == most {
            least.to_string()
        } else {
            format!("{least} or {most}")
        };
        let s = if most == 1 { "" } else { "s" };
        return Err(format!(
            "{name} takes {takes} argument{s}, not {}",
            args.len()
        ));
    }
    Ok(Node::Call(f, args))
}

fn sign(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else {
        x.signum()
    }
}

/// Floored, so it repeats across 0; 0 for a zero divisor, as in a formula.
fn modulo(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        0.0
    } else {
        a - b * (a / b).floor()
    }
}

fn number(v: ParamValue, what: &str) -> Result<f64, String> {
    v.as_number()
        .ok_or_else(|| format!("{what} takes a number, not a {}", v.kind()))
}

fn vector(v: ParamValue, what: &str) -> Result<[f64; 3], String> {
    v.as_vector()
        .ok_or_else(|| format!("{what} takes a vector, not a {}", v.kind()))
}

/// `f` on two numbers, or component by component where either is a vector or
/// a color, a number standing for all three.
fn zip(
    a: ParamValue,
    b: ParamValue,
    what: &str,
    f: impl Fn(f64, f64) -> f64,
) -> Result<ParamValue, String> {
    if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
        return Ok(f(x, y).into());
    }
    let three = |v: ParamValue| {
        v.as_number()
            .map(|n| [n; 3])
            .or(v.as_vector())
            .ok_or_else(|| format!("{what} does not take a {}", v.kind()))
    };
    let (x, y) = (three(a)?, three(b)?);
    let c = std::array::from_fn(|i| f(x[i], y[i]));
    let color = matches!(a, ParamValue::Color(_)) || matches!(b, ParamValue::Color(_));
    Ok(if color {
        ParamValue::Color(c)
    } else {
        ParamValue::Vector(c)
    })
}

fn truth(v: ParamValue) -> Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("a condition is a bool or a number, not a {}", v.kind()))
}

fn eval(n: &Node, time: f64, read: &mut Read) -> Result<ParamValue, String> {
    Ok(match n {
        Node::Const(v) => *v,
        Node::Time => time.into(),
        Node::Ref(r) => read(*r, time)?,
        Node::At(r, t) => {
            let t = number(eval(t, time, read)?, "value_at")?;
            if !t.is_finite() {
                return Err("value_at was given a time that is not finite".into());
            }
            read(*r, t)?
        }
        Node::Component(v, i) => {
            let v = eval(v, time, read)?;
            v.component(*i)
                .ok_or_else(|| {
                    format!(
                        "a {} has no component {}",
                        v.kind(),
                        ["x", "y", "z", "w"][*i]
                    )
                })?
                .into()
        }
        Node::Neg(v) => zip((-1.0).into(), eval(v, time, read)?, "-", |a, b| a * b)?,
        Node::Not(v) => (!truth(eval(v, time, read)?)?).into(),
        Node::And(a, b) => (truth(eval(a, time, read)?)? && truth(eval(b, time, read)?)?).into(),
        Node::Or(a, b) => (truth(eval(a, time, read)?)? || truth(eval(b, time, read)?)?).into(),
        Node::If(c, a, b) => {
            let pick = if truth(eval(c, time, read)?)? { a } else { b };
            eval(pick, time, read)?
        }
        Node::Binary(op, a, b) => {
            let (a, b) = (eval(a, time, read)?, eval(b, time, read)?);
            let cmp = |f: fn(f64, f64) -> bool| -> Result<ParamValue, String> {
                Ok(f(number(a, "a comparison")?, number(b, "a comparison")?).into())
            };
            match op {
                Bin::Add => zip(a, b, "+", |a, b| a + b)?,
                Bin::Sub => zip(a, b, "-", |a, b| a - b)?,
                Bin::Mul => zip(a, b, "*", |a, b| a * b)?,
                Bin::Div => zip(a, b, "/", |a, b| a / b)?,
                Bin::Mod => zip(a, b, "%", modulo)?,
                Bin::Pow => zip(a, b, "^", f64::powf)?,
                Bin::Eq => {
                    (a.as_number().is_some() && a.as_number() == b.as_number() || a == b).into()
                }
                Bin::Ne => {
                    (!(a.as_number().is_some() && a.as_number() == b.as_number() || a == b)).into()
                }
                Bin::Le => cmp(|a, b| a <= b)?,
                Bin::Ge => cmp(|a, b| a >= b)?,
                Bin::Lt => cmp(|a, b| a < b)?,
                Bin::Gt => cmp(|a, b| a > b)?,
            }
        }
        Node::Call(f, args) => {
            let mut a = [ParamValue::Number(0.0); 3];
            for (slot, arg) in a.iter_mut().zip(args) {
                *slot = eval(arg, time, read)?;
            }
            apply(*f, a, args.len(), time)?
        }
    })
}

fn apply(f: Func, a: [ParamValue; 3], n: usize, time: f64) -> Result<ParamValue, String> {
    let three = |what: &str| -> Result<[f64; 3], String> {
        Ok([
            number(a[0], what)?,
            number(a[1], what)?,
            number(a[2], what)?,
        ])
    };
    Ok(match f {
        // (the second argument is unused)
        Func::Map(f) => zip(a[0], 0.0.into(), "the function", |x, _| f(x))?,
        Func::Map2(f) => zip(a[0], a[1], "the function", f)?,
        Func::Clamp => zip(zip(a[0], a[1], "clamp", f64::max)?, a[2], "clamp", f64::min)?,
        Func::Mix => {
            let t = number(a[2], "mix's third argument")?;
            match a[0].mix(&a[1], t) {
                Some(v) if !matches!(v, ParamValue::Bool(_)) => v,
                _ => zip(a[0], a[1], "mix", |x, y| x + (y - x) * t)?,
            }
        }
        Func::Step => zip(a[0], a[1], "step", |edge, x| (x >= edge) as u8 as f64)?,
        Func::Smoothstep => {
            let (lo, hi) = (number(a[0], "smoothstep")?, number(a[1], "smoothstep")?);
            zip(a[2], 0.0.into(), "smoothstep", |x, _| {
                if lo == hi {
                    return (x >= hi) as u8 as f64;
                }
                let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            })?
        }
        Func::Length => length(vector(a[0], "length")?).into(),
        Func::Normalize => {
            let v = vector(a[0], "normalize")?;
            let l = length(v);
            let l = if l == 0.0 { 1.0 } else { l };
            v.map(|c| c / l).into()
        }
        Func::Dot => {
            let (u, v) = (vector(a[0], "dot")?, vector(a[1], "dot")?);
            (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]).into()
        }
        Func::Cross => {
            let (u, v) = (vector(a[0], "cross")?, vector(a[1], "cross")?);
            [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ]
            .into()
        }
        Func::Distance => {
            let (u, v) = (vector(a[0], "distance")?, vector(a[1], "distance")?);
            length([u[0] - v[0], u[1] - v[1], u[2] - v[2]]).into()
        }
        Func::Vec => three("vec")?.into(),
        Func::Rgb => ParamValue::Color(three("rgb")?),
        Func::Euler => ParamValue::Rotation(quaternion_from_euler(three("euler")?)),
        Func::Noise => {
            let scale = if n > 1 {
                number(a[1], "noise's scale")?
            } else {
                1.0
            };
            let p = match a[0].as_number() {
                Some(x) => [x, 0.0, 0.0],
                None => vector(a[0], "noise")?,
            };
            noise(p.map(|c| c * scale)).into()
        }
        Func::Rand => {
            let seed = number(a[0], "rand")?;
            hash([seed.floor() as i64, 0, 0]).into()
        }
        Func::Wiggle => {
            let (rate, amount) = (number(a[0], "wiggle")?, a[1]);
            let seed = if n > 2 {
                number(a[2], "wiggle's seed")?
            } else {
                0.0
            };
            // Along one axis of the noise, a row of its own per seed and
            // component, off the lattice where every row would be flat.
            let at = |c: f64| 2.0 * noise([time * rate, seed.floor() * 3.0 + c, 0.0]) - 1.0;
            match amount.as_number() {
                Some(k) => (k * at(0.0)).into(),
                None => {
                    let k = vector(amount, "wiggle")?;
                    [k[0] * at(0.0), k[1] * at(1.0), k[2] * at(2.0)].into()
                }
            }
        }
    })
}

fn length(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// XYZ Euler angles in radians, as three.js's default order.
pub(crate) fn quaternion_from_euler(e: [f64; 3]) -> [f64; 4] {
    let (s1, c1) = (e[0] / 2.0).sin_cos();
    let (s2, c2) = (e[1] / 2.0).sin_cos();
    let (s3, c3) = (e[2] / 2.0).sin_cos();
    [
        s1 * c2 * c3 + c1 * s2 * s3,
        c1 * s2 * c3 - s1 * c2 * s3,
        c1 * c2 * s3 + s1 * s2 * c3,
        c1 * c2 * c3 - s1 * s2 * s3,
    ]
}

/// A lattice point's value in [0, 1): the same on every platform, as it is
/// integer arithmetic (SplitMix64's finaliser).
fn hash(p: [i64; 3]) -> f64 {
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    for c in p {
        h = h.wrapping_add(c as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 30;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^= h >> 31;
    }
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth value noise in [0, 1].
fn noise(p: [f64; 3]) -> f64 {
    let cell = p.map(|c| c.floor());
    let f = [p[0] - cell[0], p[1] - cell[1], p[2] - cell[2]]
        .map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
    let i = cell.map(|c| c as i64);
    let mut sum = 0.0;
    for corner in 0..8 {
        let o = [corner & 1, corner >> 1 & 1, corner >> 2 & 1];
        let w: f64 = (0..3)
            .map(|k| if o[k] == 1 { f[k] } else { 1.0 - f[k] })
            .product();
        if w != 0.0 {
            sum += w * hash(std::array::from_fn(|k| i[k].wrapping_add(o[k] as i64)));
        }
    }
    sum
}
