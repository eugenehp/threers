//! Formula fields: a small expression language — Cinema 4D's Formula, a
//! line of Houdini's VEX — compiled to a [`Field`], so it is evaluated per
//! element like any other.
//!
//! ```text
//! sin(x * 4) * 0.2 + @height          a float
//! vec(0, noise(P * 3) * 0.5, 0)       a vector
//! i % 2 == 0 ? 1 : 0.25               a choice
//! ```
//!
//! - **Numbers**, `pi`, `tau`, `e`; the operators `+ - * / % ^`, comparisons
//!   `< <= > >= == !=`, `&& || !` and `c ? a : b`.
//! - **Inputs**: `P` (position), `x`, `y`, `z`, `N` (normal), `nx`, `ny`,
//!   `nz`, `i` or `index`, `id`, `@name` (a named attribute), and any
//!   variables the caller supplies (a Formula effector gives `count`).
//! - **Components**: `v.x`, `v.y`, `v.z`.
//! - **Functions**: `sin cos tan asin acos atan atan2 sqrt abs floor ceil
//!   fract round sign exp log pow min max mod clamp mix lerp step
//!   smoothstep length normalize dot cross distance vec noise rand
//!   radians degrees`. `noise(p)` or `noise(p, scale)` is fractal noise of a
//!   vector in [0, 1]; `rand(seed)` a random float per element in [0, 1].
//! - **Implicit shapes** (signed distances, negative inside — nTop's and
//!   Womp's vocabulary): `sphere(p, r)`, `box(p, size)`, `torus(p, R, r)`,
//!   and the triply periodic minimal surfaces `gyroid(p, cells)`,
//!   `schwarz(p, cells)` and `diamond(p, cells)` — `cells` repeats per
//!   unit — for Field to SDF.
//!
//! [`wrangle`] runs VEX code — Houdini's Attribute Wrangle — with these
//! names too: `@P.y += sin(@P.x * 4) * 0.1; k = noise(P); @Cd = vec(k, k, 1);`.

use super::field::{Binary, Compare, Field, Unary};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Ident(String),
    Attr(String),
    Op(&'static str),
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let ops = [
        "<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "^", "(", ")", ",", "?", ":",
        "<", ">", "!", ".",
    ];
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = i;
            while i < b.len() && ((b[i] as char).is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len()
                && (b[i] == b'e' || b[i] == b'E')
                && b.get(i + 1)
                    .is_some_and(|d| d.is_ascii_digit() || *d == b'-' || *d == b'+')
            {
                i += 2;
                while i < b.len() && (b[i] as char).is_ascii_digit() {
                    i += 1;
                }
            }
            let n: f32 = src[start..i]
                .parse()
                .map_err(|_| format!("bad number {:?} at {start}", &src[start..i]))?;
            out.push((Tok::Num(n), start));
        } else if c.is_ascii_alphabetic() || c == '_' || c == '@' {
            let start = i;
            i += 1;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            out.push((
                if let Some(name) = word.strip_prefix('@') {
                    Tok::Attr(name.to_string())
                } else {
                    Tok::Ident(word.to_string())
                },
                start,
            ));
        } else if let Some(op) = ops.iter().find(|o| src[i..].starts_with(**o)) {
            out.push((Tok::Op(op), i));
            i += op.len();
        } else {
            return Err(format!("unexpected {c:?} at {i}"));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<(Tok, usize)>,
    at: usize,
    vars: &'a [(&'a str, Field)],
    end: usize,
}

type R = Result<Field, String>;

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|t| &t.0)
    }
    fn pos(&self) -> usize {
        self.toks.get(self.at).map(|t| t.1).unwrap_or(self.end)
    }
    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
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
            Err(format!("expected {op:?} at {}", self.pos()))
        }
    }

    fn expr(&mut self) -> R {
        let c = self.or()?;
        if self.eat("?") {
            let a = self.expr()?;
            self.expect(":")?;
            let b = self.expr()?;
            return Ok(Field::switch(c, a, b));
        }
        Ok(c)
    }
    fn or(&mut self) -> R {
        let mut a = self.and()?;
        while self.eat("||") {
            a = Field::binary(Binary::Or, a, self.and()?);
        }
        Ok(a)
    }
    fn and(&mut self) -> R {
        let mut a = self.cmp()?;
        while self.eat("&&") {
            a = Field::binary(Binary::And, a, self.cmp()?);
        }
        Ok(a)
    }
    fn cmp(&mut self) -> R {
        let a = self.add()?;
        for (op, c) in [
            ("<=", Compare::LessEqual),
            (">=", Compare::GreaterEqual),
            ("==", Compare::Equal),
            ("!=", Compare::NotEqual),
            ("<", Compare::Less),
            (">", Compare::Greater),
        ] {
            if self.eat(op) {
                return Ok(Field::compare(c, a, self.add()?));
            }
        }
        Ok(a)
    }
    fn add(&mut self) -> R {
        let mut a = self.mul()?;
        loop {
            if self.eat("+") {
                a = Field::binary(Binary::Add, a, self.mul()?);
            } else if self.eat("-") {
                a = Field::binary(Binary::Subtract, a, self.mul()?);
            } else {
                return Ok(a);
            }
        }
    }
    fn mul(&mut self) -> R {
        let mut a = self.unary()?;
        loop {
            if self.eat("*") {
                a = Field::binary(Binary::Multiply, a, self.unary()?);
            } else if self.eat("/") {
                a = Field::binary(Binary::Divide, a, self.unary()?);
            } else if self.eat("%") {
                a = Field::binary(Binary::Modulo, a, self.unary()?);
            } else {
                return Ok(a);
            }
        }
    }
    fn unary(&mut self) -> R {
        if self.eat("-") {
            return Ok(Field::unary(Unary::Negate, self.unary()?));
        }
        if self.eat("!") {
            return Ok(Field::unary(Unary::Not, self.unary()?));
        }
        if self.eat("+") {
            return self.unary();
        }
        let base = self.postfix()?;
        if self.eat("^") {
            return Ok(Field::binary(Binary::Power, base, self.unary()?));
        }
        Ok(base)
    }
    fn postfix(&mut self) -> R {
        let mut v = self.primary()?;
        while self.eat(".") {
            let at = self.pos();
            match self.toks.get(self.at).map(|t| t.0.clone()) {
                Some(Tok::Ident(c)) if c == "x" || c == "y" || c == "z" => {
                    self.at += 1;
                    v = match c.as_str() {
                        "x" => v.x(),
                        "y" => v.y(),
                        _ => v.z(),
                    };
                }
                _ => return Err(format!("expected x, y or z after '.' at {at}")),
            }
        }
        Ok(v)
    }
    fn args(&mut self) -> Result<Vec<Field>, String> {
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
    fn primary(&mut self) -> R {
        let at = self.pos();
        let Some((tok, _)) = self.toks.get(self.at).cloned() else {
            return Err("the formula ends early".into());
        };
        self.at += 1;
        match tok {
            Tok::Num(n) => Ok(Field::from(n)),
            Tok::Attr(name) => Ok(match name.as_str() {
                "P" => Field::Position,
                "N" => Field::Normal,
                "ptnum" => Field::Index,
                _ => Field::attribute(&name),
            }),
            Tok::Op("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                if self.eat("(") {
                    let a = self.args()?;
                    return call(&name, a).map_err(|e| format!("{e} at {at}"));
                }
                if let Some((_, f)) = self.vars.iter().find(|(n, _)| *n == name) {
                    return Ok(f.clone());
                }
                Ok(match name.as_str() {
                    "P" | "pos" | "position" => Field::Position,
                    "N" | "normal" => Field::Normal,
                    "x" => Field::Position.x(),
                    "y" => Field::Position.y(),
                    "z" => Field::Position.z(),
                    "nx" => Field::Normal.x(),
                    "ny" => Field::Normal.y(),
                    "nz" => Field::Normal.z(),
                    "i" | "index" => Field::Index,
                    "id" => Field::Id,
                    "pi" => Field::from(std::f32::consts::PI),
                    "tau" => Field::from(std::f32::consts::TAU),
                    "e" => Field::from(std::f32::consts::E),
                    "true" => Field::from(true),
                    "false" => Field::from(false),
                    other => return Err(format!("unknown name {other:?} at {at}")),
                })
            }
            other => Err(format!("unexpected {other:?} at {at}")),
        }
    }
}

fn call(name: &str, a: Vec<Field>) -> R {
    let n = a.len();
    let want = |k: usize| {
        if n == k {
            Ok(())
        } else {
            Err(format!(
                "{name} takes {k} argument{}, not {n}",
                if k == 1 { "" } else { "s" }
            ))
        }
    };
    let mut it = a.into_iter();
    let mut next = || it.next().unwrap();
    let un = |op: Unary, f: Field| Field::unary(op, f);
    Ok(match name {
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "abs" | "floor" | "ceil"
        | "fract" | "exp" | "log" | "sign" | "length" | "normalize" => {
            want(1)?;
            let op = match name {
                "sin" => Unary::Sin,
                "cos" => Unary::Cos,
                "tan" => Unary::Tan,
                "asin" => Unary::Asin,
                "acos" => Unary::Acos,
                "atan" => Unary::Atan,
                "sqrt" => Unary::Sqrt,
                "abs" => Unary::Abs,
                "floor" => Unary::Floor,
                "ceil" => Unary::Ceil,
                "fract" => Unary::Fract,
                "exp" => Unary::Exp,
                "log" => Unary::Log,
                "sign" => Unary::Sign,
                "length" => Unary::Length,
                _ => Unary::Normalize,
            };
            un(op, next())
        }
        "round" => {
            want(1)?;
            un(Unary::Round, next())
        }
        "pow" | "min" | "max" | "mod" | "atan2" | "dot" | "cross" | "distance" => {
            want(2)?;
            let op = match name {
                "pow" => Binary::Power,
                "min" => Binary::Minimum,
                "max" => Binary::Maximum,
                "mod" => Binary::Modulo,
                "atan2" => Binary::Atan2,
                "dot" => Binary::Dot,
                "cross" => Binary::Cross,
                _ => Binary::Distance,
            };
            Field::binary(op, next(), next())
        }
        "clamp" => {
            want(3)?;
            let (x, lo, hi) = (next(), next(), next());
            x.clamp(lo, hi)
        }
        "mix" | "lerp" => {
            want(3)?;
            let (a, b, t) = (next(), next(), next());
            Field::Mix(t.into(), a.into(), b.into())
        }
        "step" => {
            want(2)?;
            let (edge, x) = (next(), next());
            Field::switch(
                Field::compare(Compare::GreaterEqual, x, edge),
                1.0.into(),
                0.0.into(),
            )
        }
        "smoothstep" => {
            want(3)?;
            let (a, b, x) = (next(), next(), next());
            let t = x.sub(a.clone()).div(b.sub(a)).clamp(0.0f32, 1.0f32);
            t.clone()
                .mul(t.clone())
                .mul(Field::from(3.0).sub(t.mul(2.0f32)))
        }
        "vec" | "vector" => {
            want(3)?;
            Field::combine(next(), next(), next())
        }
        "noise" => match n {
            1 => Field::noise(next(), 1.0),
            2 => {
                let (p, s) = (next(), next());
                match s {
                    Field::Constant(v) => Field::noise(p, v.as_float()),
                    s => Field::noise(p.mul(s), 1.0),
                }
            }
            _ => return Err(format!("noise takes 1 or 2 arguments, not {n}")),
        },
        "rand" => {
            want(1)?;
            match next() {
                Field::Constant(v) => Field::random_float(0.0, 1.0, v.as_int().max(0) as u32),
                _ => return Err("rand takes a constant seed".into()),
            }
        }
        "sphere" => {
            want(2)?;
            let (p, r) = (next(), next());
            un(Unary::Length, p).sub(r)
        }
        "box" => {
            want(2)?;
            let (p, size) = (next(), next());
            let q = un(Unary::Abs, p).sub(size.mul(0.5f32));
            let outside = un(
                Unary::Length,
                Field::binary(Binary::Maximum, q.clone(), Field::from(0.0)),
            );
            let most = Field::binary(
                Binary::Maximum,
                Field::binary(Binary::Maximum, q.clone().x(), q.clone().y()),
                q.z(),
            );
            outside.add(Field::binary(Binary::Minimum, most, Field::from(0.0)))
        }
        "torus" => {
            want(3)?;
            let (p, big, small) = (next(), next(), next());
            let ring = un(
                Unary::Length,
                Field::combine(p.clone().x(), 0.0.into(), p.clone().z()),
            )
            .sub(big);
            un(Unary::Length, Field::combine(ring, p.y(), 0.0.into())).sub(small)
        }
        "gyroid" | "schwarz" | "diamond" => {
            want(2)?;
            let (p, cells) = (next(), next());
            // Scaled so a cell is 1/cells across and the value is near a
            // distance: divided by the gradient's typical size.
            let k = std::f32::consts::TAU;
            let q = p.mul(cells.clone()).mul(k);
            let (x, y, z) = (q.clone().x(), q.clone().y(), q.z());
            let (sx, sy, sz) = (
                un(Unary::Sin, x.clone()),
                un(Unary::Sin, y.clone()),
                un(Unary::Sin, z.clone()),
            );
            let (cx, cy, cz) = (un(Unary::Cos, x), un(Unary::Cos, y), un(Unary::Cos, z));
            let v = match name {
                "gyroid" => sx
                    .clone()
                    .mul(cy.clone())
                    .add(sy.clone().mul(cz.clone()))
                    .add(sz.clone().mul(cx.clone())),
                "schwarz" => cx.add(cy).add(cz),
                _ => sx
                    .clone()
                    .mul(sy.clone())
                    .mul(sz.clone())
                    .add(sx.mul(cy.clone()).mul(cz.clone()))
                    .add(cx.clone().mul(sy).mul(cz))
                    .add(cx.mul(cy).mul(sz)),
            };
            v.div(cells.mul(k * 1.5))
        }
        "radians" => {
            want(1)?;
            next().mul(std::f32::consts::PI / 180.0)
        }
        "degrees" => {
            want(1)?;
            next().mul(180.0 / std::f32::consts::PI)
        }
        other => return Err(format!("unknown function {other:?}")),
    })
}

/// A formula as a field; `vars` are extra names it may use.
pub fn parse(src: &str, vars: &[(&str, Field)]) -> Result<Field, String> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        at: 0,
        vars,
        end: src.len(),
    };
    let f = p.expr()?;
    if p.at != p.toks.len() {
        return Err(format!("unexpected {:?} at {}", p.toks[p.at].0, p.pos()));
    }
    Ok(f)
}

impl Field {
    /// A field from a formula (see [`super::expr`]).
    pub fn formula(src: &str) -> Result<Field, String> {
        parse(src, &[])
    }
}

/// Attribute Wrangle over a domain: the code is VEX (see [`super::vex`]),
/// run once per element. The formula language's names (`P`, `x`, `N`,
/// `i`, `vec`, `noise`) work in it too, and a name assigned without a type
/// becomes a local.
pub fn wrangle(
    geometry: &super::geometry::Geometry,
    domain: super::geometry::Domain,
    code: &str,
) -> Result<super::geometry::Geometry, String> {
    super::vex::wrangle(geometry, super::vex::RunOver::from_domain(domain)?, code)
}
