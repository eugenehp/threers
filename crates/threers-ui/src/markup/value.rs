//! Values a template reads from the app's state, and the trait the state
//! gives them through.

use std::collections::BTreeMap;
use std::fmt;

/// A value as a template sees it: what `{expr}` shows, `{#if}` tests and
/// `{#each}` walks.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Value>),
    /// Fields by name, in order.
    Map(Vec<(String, Value)>),
}

impl Value {
    /// A record of `fields`.
    pub fn map<K: Into<String>>(fields: impl IntoIterator<Item = (K, Value)>) -> Value {
        Value::Map(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// As JavaScript tests it: `false`, `0`, `""`, null and nothing else
    /// are false; an empty list is false too, as a template means it.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.is_empty(),
            Value::Map(_) => true,
        }
    }

    /// As a number: a numeric string read, `true` 1, else 0 (NaN for text
    /// that is not a number).
    pub fn num(&self) -> f64 {
        match self {
            Value::Num(n) => *n,
            Value::Bool(b) => *b as u8 as f64,
            Value::Str(s) => s.trim().parse().unwrap_or(f64::NAN),
            Value::Null => 0.0,
            _ => f64::NAN,
        }
    }

    /// A field of a record (`null` if there is none); `length` of a list or
    /// text.
    pub fn field(&self, name: &str) -> Value {
        match (self, name) {
            (Value::Map(m), _) => m
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
            (Value::List(l), "length") => Value::Num(l.len() as f64),
            (Value::Str(s), "length") => Value::Num(s.chars().count() as f64),
            _ => Value::Null,
        }
    }

    /// An item of a list by place, or a field by name.
    pub fn index(&self, at: &Value) -> Value {
        match (self, at) {
            (Value::List(l), Value::Num(n)) if *n >= 0.0 => {
                l.get(*n as usize).cloned().unwrap_or_default()
            }
            (Value::Str(s), Value::Num(n)) if *n >= 0.0 => s
                .chars()
                .nth(*n as usize)
                .map_or(Value::Null, |c| Value::Str(c.to_string())),
            (_, Value::Str(k)) => self.field(k),
            _ => Value::Null,
        }
    }

    /// The items to walk in `{#each}`: a list's, a record's values, a
    /// number's 0 to n − 1.
    pub fn items(&self) -> Vec<Value> {
        match self {
            Value::List(l) => l.clone(),
            Value::Map(m) => m.iter().map(|(_, v)| v.clone()).collect(),
            Value::Num(n) if *n > 0.0 => (0..*n as usize).map(|i| Value::Num(i as f64)).collect(),
            _ => vec![],
        }
    }

    /// Changes the place `path` names inside it to `to` (records and lists
    /// made as needed).
    pub(crate) fn set_in(&mut self, path: &[Value], to: Value) {
        let Some((first, rest)) = path.split_first() else {
            *self = to;
            return;
        };
        match first {
            Value::Num(n) if *n >= 0.0 => {
                if !matches!(self, Value::List(_)) {
                    *self = Value::List(vec![]);
                }
                if let Value::List(l) = self {
                    let i = *n as usize;
                    if l.len() <= i {
                        l.resize(i + 1, Value::Null);
                    }
                    l[i].set_in(rest, to);
                }
            }
            key => {
                let key = key.to_string();
                if !matches!(self, Value::Map(_)) {
                    *self = Value::Map(vec![]);
                }
                if let Value::Map(m) = self {
                    match m.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, v)) => v.set_in(rest, to),
                        None => {
                            let mut v = Value::Null;
                            v.set_in(rest, to);
                            m.push((key, v));
                        }
                    }
                }
            }
        }
    }
}

impl fmt::Display for Value {
    /// As text appears in a template: whole numbers without a fraction,
    /// null as nothing, lists joined by commas.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => Ok(()),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => write!(f, "{}", *n as i64),
            Value::Num(n) => write!(f, "{n}"),
            Value::Str(s) => f.write_str(s),
            Value::List(l) => {
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{v}")?;
                }
                Ok(())
            }
            Value::Map(_) => f.write_str("[object]"),
        }
    }
}

macro_rules! from_num {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(v: $t) -> Value {
                Value::Num(v as f64)
            }
        }
        impl FromValue for $t {
            fn from_value(v: &Value) -> Option<$t> {
                let n = v.num();
                n.is_finite().then_some(n as $t)
            }
        }
    )*};
}
from_num!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

impl From<bool> for Value {
    fn from(v: bool) -> Value {
        Value::Bool(v)
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Value {
        Value::Str(v.to_owned())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Value {
        Value::Str(v)
    }
}

impl From<&String> for Value {
    fn from(v: &String) -> Value {
        Value::Str(v.clone())
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Value {
        Value::List(v.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Value {
        v.map_or(Value::Null, Into::into)
    }
}

impl<T: Into<Value>> From<BTreeMap<String, T>> for Value {
    fn from(v: BTreeMap<String, T>) -> Value {
        Value::Map(v.into_iter().map(|(k, v)| (k, v.into())).collect())
    }
}

/// A Rust value back from a template's (what `bind:` and assignments in
/// handlers write).
pub trait FromValue: Sized {
    fn from_value(v: &Value) -> Option<Self>;
}

impl FromValue for bool {
    fn from_value(v: &Value) -> Option<bool> {
        Some(v.truthy())
    }
}

impl FromValue for String {
    fn from_value(v: &Value) -> Option<String> {
        Some(v.to_string())
    }
}

impl FromValue for Value {
    fn from_value(v: &Value) -> Option<Value> {
        Some(v.clone())
    }
}

impl<T: FromValue> FromValue for Vec<T> {
    fn from_value(v: &Value) -> Option<Vec<T>> {
        match v {
            Value::List(l) => l.iter().map(T::from_value).collect(),
            _ => None,
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: &Value) -> Option<Option<T>> {
        match v {
            Value::Null => Some(None),
            v => T::from_value(v).map(Some),
        }
    }
}

/// The app's state as a template reads and changes it: its fields by name,
/// and the actions handlers call.
///
/// Write it by hand, or with [`model_fields!`](crate::model_fields) for the
/// fields:
///
/// ```
/// use threers_ui::markup::{Model, Value};
///
/// struct Counter { count: i32, step: i32 }
/// impl Model for Counter {
///     threers_ui::model_fields!(count, step);
///     fn call(&mut self, action: &str, _: &[Value]) {
///         if action == "increment" { self.count += self.step }
///     }
/// }
/// let mut c = Counter { count: 1, step: 2 };
/// c.set("count", Value::Num(5.0));
/// c.call("increment", &[]);
/// assert_eq!(c.get("count"), Value::Num(7.0));
/// ```
pub trait Model {
    /// The field `name` (`null` if there is none).
    fn get(&self, name: &str) -> Value;
    /// Sets the field `name` (from `bind:` and assignments in handlers).
    fn set(&mut self, name: &str, value: Value) {
        let _ = (name, value);
    }
    /// Does the action `name` (a handler's `save()`, `remove(item.id)`).
    fn call(&mut self, action: &str, args: &[Value]) {
        let _ = (action, args);
    }
}

/// A state that is only fields, by name: for trying a template out.
impl Model for BTreeMap<String, Value> {
    fn get(&self, name: &str) -> Value {
        BTreeMap::get(self, name).cloned().unwrap_or_default()
    }

    fn set(&mut self, name: &str, value: Value) {
        self.insert(name.to_owned(), value);
    }
}

/// [`Model::get`] and [`Model::set`] for the fields named, inside an
/// `impl Model for …` block: each field converts to a [`Value`] (`Into`) and
/// back ([`FromValue`]).
#[macro_export]
macro_rules! model_fields {
    ($($field:ident),* $(,)?) => {
        fn get(&self, name: &str) -> $crate::markup::Value {
            match name {
                $(stringify!($field) => $crate::markup::Value::from(self.$field.clone()),)*
                _ => $crate::markup::Value::Null,
            }
        }
        fn set(&mut self, name: &str, value: $crate::markup::Value) {
            match name {
                $(stringify!($field) => {
                    if let Some(v) = $crate::markup::FromValue::from_value(&value) {
                        self.$field = v;
                    }
                })*
                _ => {}
            }
        }
    };
}

/// [`Value`] conversions both ways for a struct of the fields named, so a
/// list of them can be a template's `{#each}` (the struct must be
/// `Default`; fields a value leaves out keep the default).
///
/// ```
/// use threers_ui::markup::{FromValue, Value};
///
/// #[derive(Clone, Default, PartialEq, Debug)]
/// struct Item { id: u32, title: String, done: bool }
/// threers_ui::model_record!(Item { id, title, done });
///
/// let v = Value::from(Item { id: 1, title: "milk".into(), done: false });
/// assert_eq!(v.field("title"), Value::Str("milk".into()));
/// assert_eq!(Item::from_value(&v).unwrap().id, 1);
/// ```
#[macro_export]
macro_rules! model_record {
    ($t:ty { $($field:ident),* $(,)? }) => {
        impl From<$t> for $crate::markup::Value {
            fn from(r: $t) -> $crate::markup::Value {
                $crate::markup::Value::map([
                    $((stringify!($field), $crate::markup::Value::from(r.$field.clone())),)*
                ])
            }
        }
        impl $crate::markup::FromValue for $t {
            fn from_value(v: &$crate::markup::Value) -> Option<$t> {
                let mut r = <$t>::default();
                $(
                    if let Some(f) = $crate::markup::FromValue::from_value(&v.field(stringify!($field))) {
                        r.$field = f;
                    }
                )*
                Some(r)
            }
        }
    };
}
