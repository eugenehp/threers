//! A small interpreter for the functions of a naga module: enough of the IR
//! to run the straight-line WGSL this crate generates — scalars, vectors,
//! structs, locals, `if`, calls and the handful of builtins it uses.
//!
//! It exists so the tests can ask the generated shader what it computes
//! instead of trusting that the text resembles the Rust. Floating-point
//! builtins are Rust's, so an agreement to within a few units in the last
//! place is the most that can be asked of `exp`, `sin` or `pow`; integer
//! arithmetic is exact.
//!
//! Anything outside that subset — loops, atomics, buffers — panics, which
//! in a test is the right way to say "this function is not one I can run".

#![allow(dead_code)]

use naga::{
    Arena, BinaryOperator as B, Block, Expression as E, Function, Handle, Literal,
    MathFunction as M, Module, ScalarKind, Statement as S, Type, TypeInner, UnaryOperator as U,
};
use threers_math::Vector3;
use threers_vfx::Particle;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    F32(f32),
    U32(u32),
    I32(i32),
    Bool(bool),
    /// A vector's components or a struct's members.
    Composite(Vec<Value>),
    /// A pointer into a local variable: which one, and the member path.
    Pointer(usize, Vec<u32>),
}

impl Value {
    pub fn vec3(v: Vector3) -> Self {
        Value::Composite(vec![Value::F32(v.x), Value::F32(v.y), Value::F32(v.z)])
    }

    pub fn vec4(v: [f32; 4]) -> Self {
        Value::Composite(v.iter().map(|&c| Value::F32(c)).collect())
    }

    /// A `VfxParticle`, members in the struct's order.
    pub fn particle(p: &Particle) -> Self {
        Value::Composite(vec![
            Value::vec3(p.position),
            Value::F32(p.age),
            Value::vec3(p.velocity),
            Value::F32(p.lifetime),
            Value::vec4(p.color),
            Value::vec4(p.base_color),
            Value::F32(p.size),
            Value::F32(p.base_size),
            Value::U32(p.index),
            Value::U32(p.tag),
        ])
    }

    pub fn f32(&self) -> f32 {
        match self {
            Value::F32(v) => *v,
            other => panic!("expected an f32, found {other:?}"),
        }
    }

    pub fn u32(&self) -> u32 {
        match self {
            Value::U32(v) => *v,
            other => panic!("expected a u32, found {other:?}"),
        }
    }

    fn bool(&self) -> bool {
        match self {
            Value::Bool(v) => *v,
            other => panic!("expected a bool, found {other:?}"),
        }
    }

    fn parts(&self) -> &[Value] {
        match self {
            Value::Composite(v) => v,
            other => panic!("expected a vector or struct, found {other:?}"),
        }
    }

    pub fn floats(&self) -> Vec<f32> {
        self.parts().iter().map(Value::f32).collect()
    }

    pub fn to_vec3(&self) -> Vector3 {
        let f = self.floats();
        assert_eq!(f.len(), 3);
        Vector3::new(f[0], f[1], f[2])
    }

    pub fn to_vec4(&self) -> [f32; 4] {
        let f = self.floats();
        [f[0], f[1], f[2], f[3]]
    }

    pub fn to_particle(&self) -> Particle {
        let m = self.parts();
        assert_eq!(m.len(), 10, "not a VfxParticle");
        Particle {
            position: m[0].to_vec3(),
            age: m[1].f32(),
            velocity: m[2].to_vec3(),
            lifetime: m[3].f32(),
            color: m[4].to_vec4(),
            base_color: m[5].to_vec4(),
            size: m[6].f32(),
            base_size: m[7].f32(),
            index: m[8].u32(),
            tag: m[9].u32(),
        }
    }
}

/// One call's state.
struct Frame<'a> {
    function: &'a Function,
    arguments: Vec<Value>,
    locals: Vec<Value>,
    /// Expression values, filled as `Emit` statements reach them.
    cache: Vec<Option<Value>>,
}

pub struct Interp {
    module: Module,
}

impl Interp {
    /// Parses and validates `source`; panics with naga's message if either fails.
    pub fn new(source: &str) -> Self {
        Self {
            module: parse(source),
        }
    }

    pub fn module(&self) -> &Module {
        &self.module
    }

    pub fn has(&self, name: &str) -> bool {
        self.module
            .functions
            .iter()
            .any(|(_, f)| f.name.as_deref() == Some(name))
    }

    /// Calls the function called `name`.
    pub fn call(&self, name: &str, arguments: &[Value]) -> Value {
        let (_, function) = self
            .module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no function {name} in the shader"));
        assert_eq!(
            function.arguments.len(),
            arguments.len(),
            "argument count of {name}"
        );
        self.run(function, arguments.to_vec())
            .unwrap_or_else(|| panic!("{name} returned nothing"))
    }

    fn run(&self, function: &Function, arguments: Vec<Value>) -> Option<Value> {
        let mut frame = Frame {
            function,
            arguments,
            locals: function
                .local_variables
                .iter()
                .map(|(_, v)| self.zero(v.ty))
                .collect(),
            cache: vec![None; function.expressions.len()],
        };
        for (handle, variable) in function.local_variables.iter() {
            if let Some(init) = variable.init {
                frame.locals[handle.index()] = self.value(&mut frame, init);
            }
        }
        self.block(&mut frame, &function.body).flatten()
    }

    /// Runs a block. `Some` means a `return` was reached, with its value.
    fn block(&self, frame: &mut Frame, block: &Block) -> Option<Option<Value>> {
        for statement in block.iter() {
            match statement {
                S::Emit(range) => {
                    for handle in range.clone() {
                        let v = self.compute(frame, handle);
                        frame.cache[handle.index()] = Some(v);
                    }
                }
                S::Block(inner) => {
                    if let Some(done) = self.block(frame, inner) {
                        return Some(done);
                    }
                }
                S::If {
                    condition,
                    accept,
                    reject,
                } => {
                    let branch = if self.value(frame, *condition).bool() {
                        accept
                    } else {
                        reject
                    };
                    if let Some(done) = self.block(frame, branch) {
                        return Some(done);
                    }
                }
                S::Return { value } => return Some(value.map(|h| self.value(frame, h))),
                S::Store { pointer, value } => {
                    let (target, v) = (self.value(frame, *pointer), self.value(frame, *value));
                    let Value::Pointer(local, path) = target else {
                        panic!("store through {target:?}")
                    };
                    let mut slot = &mut frame.locals[local];
                    for index in path {
                        let Value::Composite(parts) = slot else {
                            panic!("indexing a scalar")
                        };
                        slot = &mut parts[index as usize];
                    }
                    *slot = v;
                }
                S::Call {
                    function,
                    arguments,
                    result,
                } => {
                    let arguments = arguments.iter().map(|&h| self.value(frame, h)).collect();
                    let returned = self.run(&self.module.functions[*function], arguments);
                    if let Some(result) = result {
                        frame.cache[result.index()] = returned;
                    }
                }
                other => panic!("statement outside the interpreter's subset: {other:?}"),
            }
        }
        None
    }

    /// An expression's value: the cached one if an `Emit` has been through
    /// it, and otherwise computed now — which is right for the expressions
    /// naga never emits (literals, constants, arguments, variable pointers),
    /// since those cannot change.
    fn value(&self, frame: &mut Frame, handle: Handle<E>) -> Value {
        if let Some(v) = &frame.cache[handle.index()] {
            return v.clone();
        }
        let v = self.compute(frame, handle);
        frame.cache[handle.index()] = Some(v.clone());
        v
    }

    fn compute(&self, frame: &mut Frame, handle: Handle<E>) -> Value {
        let function = frame.function;
        match &function.expressions[handle] {
            E::FunctionArgument(i) => frame.arguments[*i as usize].clone(),
            E::LocalVariable(local) => Value::Pointer(local.index(), Vec::new()),
            E::Load { pointer } => match self.value(frame, *pointer) {
                Value::Pointer(local, path) => path
                    .iter()
                    .fold(&frame.locals[local], |v, &i| &v.parts()[i as usize])
                    .clone(),
                other => panic!("load through {other:?}"),
            },
            E::CallResult(_) => panic!("a call's result read before the call"),
            other => self.pure(other, &mut |h| self.value(frame, h)),
        }
    }

    /// A module-level constant expression.
    fn global(&self, arena: &Arena<E>, handle: Handle<E>) -> Value {
        self.pure(&arena[handle], &mut |h| self.global(arena, h))
    }

    /// The expressions that depend only on their operands; `operand` fetches
    /// one.
    fn pure(&self, expression: &E, operand: &mut dyn FnMut(Handle<E>) -> Value) -> Value {
        match *expression {
            E::Literal(Literal::F32(v)) => Value::F32(v),
            E::Literal(Literal::U32(v)) => Value::U32(v),
            E::Literal(Literal::I32(v)) => Value::I32(v),
            E::Literal(Literal::Bool(v)) => Value::Bool(v),
            E::Constant(c) => self.global(
                &self.module.global_expressions,
                self.module.constants[c].init,
            ),
            E::ZeroValue(ty) => self.zero(ty),
            E::Compose { ty, ref components } => {
                let parts: Vec<Value> = components.iter().map(|&h| operand(h)).collect();
                match self.module.types[ty].inner {
                    // vec4(vec3, f32) and the like: a vector is built from
                    // the scalars of its arguments.
                    TypeInner::Vector { .. } => Value::Composite(
                        parts
                            .into_iter()
                            .flat_map(|p| match p {
                                Value::Composite(inner) => inner,
                                scalar => vec![scalar],
                            })
                            .collect(),
                    ),
                    _ => Value::Composite(parts),
                }
            }
            E::AccessIndex { base, index } => match operand(base) {
                Value::Pointer(local, mut path) => {
                    path.push(index);
                    Value::Pointer(local, path)
                }
                value => value.parts()[index as usize].clone(),
            },
            E::Splat { size, value } => Value::Composite(vec![operand(value); size as usize]),
            E::Swizzle {
                size,
                vector,
                pattern,
            } => {
                let v = operand(vector);
                Value::Composite(
                    pattern[..size as usize]
                        .iter()
                        .map(|&c| v.parts()[c as usize].clone())
                        .collect(),
                )
            }
            E::Unary { op, expr } => map1(&operand(expr), &|v| match (op, v) {
                (U::Negate, Value::F32(x)) => Value::F32(-x),
                (U::Negate, Value::I32(x)) => Value::I32(x.wrapping_neg()),
                (U::LogicalNot, Value::Bool(x)) => Value::Bool(!x),
                (U::BitwiseNot, Value::U32(x)) => Value::U32(!x),
                other => panic!("unary {other:?}"),
            }),
            E::Binary { op, left, right } => {
                let (l, r) = (operand(left), operand(right));
                map2(&l, &r, &|a, b| binary(op, a, b))
            }
            E::Select {
                condition,
                accept,
                reject,
            } => {
                if operand(condition).bool() {
                    operand(accept)
                } else {
                    operand(reject)
                }
            }
            E::Math {
                fun,
                arg,
                arg1,
                arg2,
                arg3: _,
            } => {
                let a = operand(arg);
                let b = arg1.map(&mut *operand);
                let c = arg2.map(&mut *operand);
                math(fun, &a, b.as_ref(), c.as_ref())
            }
            E::As {
                expr,
                kind,
                convert,
            } => map1(&operand(expr), &|v| cast(v, kind, convert.is_some())),
            ref other => panic!("expression outside the interpreter's subset: {other:?}"),
        }
    }

    fn zero(&self, ty: Handle<Type>) -> Value {
        match &self.module.types[ty].inner {
            TypeInner::Scalar(s) => zero_scalar(s.kind),
            TypeInner::Vector { size, scalar } => {
                Value::Composite(vec![zero_scalar(scalar.kind); *size as usize])
            }
            TypeInner::Struct { members, .. } => {
                Value::Composite(members.iter().map(|m| self.zero(m.ty)).collect())
            }
            other => panic!("no zero value for {other:?}"),
        }
    }
}

/// Parses and validates WGSL, panicking with naga's own report on failure.
pub fn parse(source: &str) -> Module {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(module) => module,
        Err(e) => panic!(
            "WGSL does not parse:\n{}\n{}",
            e.emit_to_string(source),
            numbered(source)
        ),
    };
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    if let Err(e) = validator.validate(&module) {
        panic!(
            "WGSL does not validate:\n{}\n{}",
            e.emit_to_string(source),
            numbered(source)
        );
    }
    module
}

fn numbered(source: &str) -> String {
    source
        .lines()
        .enumerate()
        .map(|(i, l)| format!("{:4} {l}\n", i + 1))
        .collect()
}

fn zero_scalar(kind: ScalarKind) -> Value {
    match kind {
        ScalarKind::Float => Value::F32(0.0),
        ScalarKind::Uint => Value::U32(0),
        ScalarKind::Sint => Value::I32(0),
        ScalarKind::Bool => Value::Bool(false),
        other => panic!("no zero value for {other:?}"),
    }
}

/// Applies a scalar function to a scalar or to each component of a vector.
fn map1(v: &Value, f: &dyn Fn(&Value) -> Value) -> Value {
    match v {
        Value::Composite(parts) => Value::Composite(parts.iter().map(f).collect()),
        scalar => f(scalar),
    }
}

/// The same for two operands, a scalar spreading across a vector.
fn map2(a: &Value, b: &Value, f: &dyn Fn(&Value, &Value) -> Value) -> Value {
    match (a, b) {
        (Value::Composite(x), Value::Composite(y)) => {
            assert_eq!(x.len(), y.len(), "vectors of different sizes");
            Value::Composite(x.iter().zip(y).map(|(p, q)| f(p, q)).collect())
        }
        (Value::Composite(x), s) => Value::Composite(x.iter().map(|p| f(p, s)).collect()),
        (s, Value::Composite(y)) => Value::Composite(y.iter().map(|q| f(s, q)).collect()),
        (s, t) => f(s, t),
    }
}

fn map3(a: &Value, b: &Value, c: &Value, f: &dyn Fn(f32, f32, f32) -> f32) -> Value {
    match a {
        Value::Composite(x) => {
            let pick = |v: &Value, i: usize| match v {
                Value::Composite(parts) => parts[i].f32(),
                scalar => scalar.f32(),
            };
            Value::Composite(
                (0..x.len())
                    .map(|i| Value::F32(f(x[i].f32(), pick(b, i), pick(c, i))))
                    .collect(),
            )
        }
        scalar => Value::F32(f(scalar.f32(), b.f32(), c.f32())),
    }
}

fn binary(op: B, a: &Value, b: &Value) -> Value {
    match (a, b) {
        (&Value::F32(x), &Value::F32(y)) => match op {
            B::Add => Value::F32(x + y),
            B::Subtract => Value::F32(x - y),
            B::Multiply => Value::F32(x * y),
            B::Divide => Value::F32(x / y),
            B::Equal => Value::Bool(x == y),
            B::NotEqual => Value::Bool(x != y),
            B::Less => Value::Bool(x < y),
            B::LessEqual => Value::Bool(x <= y),
            B::Greater => Value::Bool(x > y),
            B::GreaterEqual => Value::Bool(x >= y),
            other => panic!("{other:?} on floats"),
        },
        // WGSL's unsigned arithmetic wraps; division by zero gives the
        // dividend; a shift uses the low five bits of its amount.
        (&Value::U32(x), &Value::U32(y)) => match op {
            B::Add => Value::U32(x.wrapping_add(y)),
            B::Subtract => Value::U32(x.wrapping_sub(y)),
            B::Multiply => Value::U32(x.wrapping_mul(y)),
            B::Divide => Value::U32(x.checked_div(y).unwrap_or(x)),
            B::And => Value::U32(x & y),
            B::ExclusiveOr => Value::U32(x ^ y),
            B::InclusiveOr => Value::U32(x | y),
            B::ShiftLeft => Value::U32(x.wrapping_shl(y)),
            B::ShiftRight => Value::U32(x.wrapping_shr(y)),
            B::Equal => Value::Bool(x == y),
            B::NotEqual => Value::Bool(x != y),
            B::Less => Value::Bool(x < y),
            B::LessEqual => Value::Bool(x <= y),
            B::Greater => Value::Bool(x > y),
            B::GreaterEqual => Value::Bool(x >= y),
            other => panic!("{other:?} on unsigned integers"),
        },
        (&Value::I32(x), &Value::I32(y)) => match op {
            B::Add => Value::I32(x.wrapping_add(y)),
            B::Subtract => Value::I32(x.wrapping_sub(y)),
            B::Multiply => Value::I32(x.wrapping_mul(y)),
            B::Equal => Value::Bool(x == y),
            B::NotEqual => Value::Bool(x != y),
            B::Less => Value::Bool(x < y),
            B::Greater => Value::Bool(x > y),
            other => panic!("{other:?} on signed integers"),
        },
        (&Value::Bool(x), &Value::Bool(y)) => match op {
            B::LogicalAnd => Value::Bool(x && y),
            B::LogicalOr => Value::Bool(x || y),
            B::Equal => Value::Bool(x == y),
            B::NotEqual => Value::Bool(x != y),
            other => panic!("{other:?} on booleans"),
        },
        other => panic!("{op:?} on {other:?}"),
    }
}

fn math(fun: M, a: &Value, b: Option<&Value>, c: Option<&Value>) -> Value {
    let unary = |f: &dyn Fn(f32) -> f32| map1(a, &|v| Value::F32(f(v.f32())));
    let second = || b.expect("a second argument");
    let both =
        |f: &dyn Fn(f32, f32) -> f32| map2(a, second(), &|x, y| Value::F32(f(x.f32(), y.f32())));
    let dot = |x: &Value, y: &Value| {
        x.floats()
            .iter()
            .zip(y.floats())
            .map(|(p, q)| p * q)
            .sum::<f32>()
    };
    match fun {
        M::Abs => unary(&f32::abs),
        M::Floor => unary(&f32::floor),
        M::Exp => unary(&f32::exp),
        M::Sqrt => unary(&f32::sqrt),
        M::Sin => unary(&f32::sin),
        M::Cos => unary(&f32::cos),
        M::Min => both(&f32::min),
        M::Max => both(&f32::max),
        M::Pow => both(&f32::powf),
        // WGSL defines clamp as min(max(e, low), high).
        M::Clamp => map3(
            a,
            second(),
            c.expect("a third argument"),
            &|e, low, high| e.max(low).min(high),
        ),
        M::Dot => Value::F32(dot(a, second())),
        M::Length => Value::F32(dot(a, a).sqrt()),
        M::Cross => Value::vec3(a.to_vec3().cross(second().to_vec3())),
        other => panic!("builtin outside the interpreter's subset: {other:?}"),
    }
}

/// `convert` is a numeric conversion (`f32(x)`); otherwise a `bitcast`.
fn cast(v: &Value, kind: ScalarKind, convert: bool) -> Value {
    match (v, kind, convert) {
        (&Value::F32(x), ScalarKind::Float, _) => Value::F32(x),
        (&Value::U32(x), ScalarKind::Uint, _) => Value::U32(x),
        (&Value::I32(x), ScalarKind::Sint, _) => Value::I32(x),
        (&Value::U32(x), ScalarKind::Float, true) => Value::F32(x as f32),
        (&Value::I32(x), ScalarKind::Float, true) => Value::F32(x as f32),
        // Rust's float-to-int casts saturate, as WGSL's conversions do.
        (&Value::F32(x), ScalarKind::Sint, true) => Value::I32(x as i32),
        (&Value::F32(x), ScalarKind::Uint, true) => Value::U32(x as u32),
        (&Value::I32(x), ScalarKind::Uint, _) => Value::U32(x as u32),
        (&Value::U32(x), ScalarKind::Sint, _) => Value::I32(x as i32),
        (&Value::F32(x), ScalarKind::Uint, false) => Value::U32(x.to_bits()),
        (&Value::U32(x), ScalarKind::Float, false) => Value::F32(f32::from_bits(x)),
        other => panic!("cast {other:?}"),
    }
}
