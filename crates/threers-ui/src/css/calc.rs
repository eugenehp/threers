//! Math in a length: `calc(100% / 3)`, `calc(50% - 1px)`, with brackets
//! inside, and `min()`, `max()` and `clamp()` (in a `calc()` or on their own).

use crate::Length;

/// What a part of the sum is worth.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    /// A plain number (a factor; in a sum, pixels, as [`super::length`]
    /// takes them).
    Number(f32),
    /// A percentage and pixels: `percent` whether there was a percentage
    /// at all (`50% - 50%` is still one).
    Length {
        percent: f32,
        px: f32,
        any_percent: bool,
    },
}

impl Value {
    fn length(self) -> (f32, f32, bool) {
        match self {
            Value::Number(n) => (0.0, n, false),
            Value::Length {
                percent,
                px,
                any_percent,
            } => (percent, px, any_percent),
        }
    }

    fn scaled(self, k: f32) -> Value {
        match self {
            Value::Number(n) => Value::Number(n * k),
            Value::Length {
                percent,
                px,
                any_percent,
            } => Value::Length {
                percent: percent * k,
                px: px * k,
                any_percent,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Value(Value),
    Op(char),
    /// `min(`, `max(`, `clamp(`, `calc(`, or a bracket on its own (`(`).
    Open(String),
    Close,
    Comma,
}

fn tokens(expr: &str) -> Option<Vec<Token>> {
    let mut out: Vec<Token> = vec![];
    let b: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let signed = (c == '-' || c == '+')
            && b.get(i + 1)
                .is_some_and(|d| d.is_ascii_digit() || *d == '.');
        // (a sign after a value is an operator, unless no space set it apart
        // and an operator does not come first)
        let after_value = matches!(out.last(), Some(Token::Value(_) | Token::Close));
        if c.is_ascii_digit()
            || c == '.'
            || (signed && !after_value)
            || (signed && after_value && i > 0 && !b[i - 1].is_whitespace())
        {
            if signed && after_value {
                out.push(Token::Op('+'));
            }
            let start = i;
            i += 1;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            let n: f32 = b[start..i].iter().collect::<String>().parse().ok()?;
            let v = if b.get(i) == Some(&'%') {
                i += 1;
                Value::Length {
                    percent: n,
                    px: 0.0,
                    any_percent: true,
                }
            } else if b.get(i) == Some(&'p') && b.get(i + 1) == Some(&'x') {
                i += 2;
                Value::Length {
                    percent: 0.0,
                    px: n,
                    any_percent: false,
                }
            } else {
                Value::Number(n)
            };
            // (a unit not known, `1em`: not a length)
            if b.get(i).is_some_and(|c| c.is_alphabetic()) {
                return None;
            }
            out.push(Token::Value(v));
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            let name: String = b[start..i].iter().collect::<String>().to_ascii_lowercase();
            if b.get(i) != Some(&'(') || !matches!(name.as_str(), "calc" | "min" | "max" | "clamp")
            {
                return None;
            }
            i += 1;
            out.push(Token::Open(name));
            continue;
        }
        out.push(match c {
            '+' | '-' | '*' | '/' => Token::Op(c),
            '(' => Token::Open(String::new()),
            ')' => Token::Close,
            ',' => Token::Comma,
            _ => return None,
        });
        i += 1;
    }
    Some(out)
}

/// Reads a sum from `t` at `*at`: terms added and taken away.
fn sum(t: &[Token], at: &mut usize) -> Option<Value> {
    let mut total = product(t, at)?;
    while let Some(Token::Op(op @ ('+' | '-'))) = t.get(*at) {
        *at += 1;
        let next = product(t, at)?;
        let k = if *op == '-' { -1.0 } else { 1.0 };
        total = match (total, next) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a + k * b),
            (a, b) => {
                let (p1, x1, a1) = a.length();
                let (p2, x2, a2) = b.length();
                Value::Length {
                    percent: p1 + k * p2,
                    px: x1 + k * x2,
                    any_percent: a1 || a2,
                }
            }
        };
    }
    Some(total)
}

/// A product: factors multiplied (one of each two a plain number) and
/// divided by plain numbers.
fn product(t: &[Token], at: &mut usize) -> Option<Value> {
    let mut v = factor(t, at)?;
    while let Some(Token::Op(op @ ('*' | '/'))) = t.get(*at) {
        *at += 1;
        let w = factor(t, at)?;
        v = match (*op, v, w) {
            ('*', v, Value::Number(k)) | ('*', Value::Number(k), v) => v.scaled(k),
            ('/', v, Value::Number(k)) if k != 0.0 => v.scaled(1.0 / k),
            _ => return None,
        };
    }
    Some(v)
}

fn factor(t: &[Token], at: &mut usize) -> Option<Value> {
    match t.get(*at)?.clone() {
        Token::Value(v) => {
            *at += 1;
            Some(v)
        }
        Token::Op('-') => {
            *at += 1;
            Some(factor(t, at)?.scaled(-1.0))
        }
        Token::Open(name) => {
            *at += 1;
            let mut args = vec![sum(t, at)?];
            while t.get(*at) == Some(&Token::Comma) {
                *at += 1;
                args.push(sum(t, at)?);
            }
            if t.get(*at) != Some(&Token::Close) {
                return None;
            }
            *at += 1;
            match (name.as_str(), args.as_slice()) {
                ("" | "calc", [v]) => Some(*v),
                ("min", [_, ..]) => pick(&args, f32::min),
                ("max", [_, ..]) => pick(&args, f32::max),
                ("clamp", [low, v, high]) => {
                    let v = pick(&[*v, *high], f32::min)?;
                    pick(&[*low, v], f32::max)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// The least (or greatest) of `values`, all of one kind: pixels (and plain
/// numbers), or percentages. (Of both, which is less depends on the box:
/// not a length here.)
fn pick(values: &[Value], f: fn(f32, f32) -> f32) -> Option<Value> {
    let all_px = values.iter().all(|v| !v.length().2);
    let all_percent = values.iter().all(|v| {
        let (_, px, any) = v.length();
        any && px == 0.0
    });
    let numbers = values.iter().all(|v| matches!(v, Value::Number(_)));
    let best = values
        .iter()
        .map(|v| {
            let (p, x, _) = v.length();
            if all_percent {
                p
            } else {
                x
            }
        })
        .reduce(f)?;
    if numbers {
        Some(Value::Number(best))
    } else if all_px {
        Some(Value::Length {
            percent: 0.0,
            px: best,
            any_percent: false,
        })
    } else if all_percent {
        Some(Value::Length {
            percent: best,
            px: 0.0,
            any_percent: true,
        })
    } else {
        None
    }
}

/// A `calc()`'s inside (or a whole `min()`, `max()`, `clamp()`), worked
/// out: percentages and pixels added and taken away, multiplied and
/// divided by plain numbers, in brackets, the least, greatest or clamped of
/// values of one unit. (`- 1px` squeezed to `-1px`, as `style!` writes it,
/// is taken away.)
pub(super) fn calc(expr: &str) -> Option<Length> {
    let t = tokens(expr)?;
    let mut at = 0;
    let v = sum(&t, &mut at)?;
    if at != t.len() {
        return None;
    }
    let (percent, px, any_percent) = v.length();
    Some(match (any_percent, px != 0.0) {
        (true, true) => Length::PercentPlus(percent, px),
        (true, false) => Length::Percent(percent),
        (false, _) => Length::Px(px),
    })
}

#[cfg(test)]
mod tests {
    use crate::css::length;
    use crate::Length;

    #[test]
    fn a_calc_of_one_unit_is_worked_out() {
        assert_eq!(length("calc(100% / 4)"), Some(Length::Percent(25.0)));
        assert_eq!(length("calc(8px * 2 + 4px)"), Some(Length::Px(20.0)));
        assert_eq!(length("calc(2 * 10px - 5px)"), Some(Length::Px(15.0)));
        assert_eq!(length("calc(50% -10%)"), Some(Length::Percent(40.0)));
        assert_eq!(length("calc(-4px)"), Some(Length::Px(-4.0)));
    }

    #[test]
    fn a_calc_of_a_percentage_and_pixels_is_both() {
        assert_eq!(
            length("calc(88.472% -1px)"),
            Some(Length::PercentPlus(88.472, -1.0))
        );
        assert_eq!(
            length("calc(100% - 2 * 8px)"),
            Some(Length::PercentPlus(100.0, -16.0))
        );
        assert_eq!(
            Length::PercentPlus(50.0, -1.0).resolve(Some(200.0)),
            Some(99.0)
        );
        assert_eq!(Length::PercentPlus(50.0, -1.0).resolve(None), None);
    }

    /// Laid out: half the box, less 10 pixels.
    #[test]
    fn a_box_at_calc_of_both_is_placed_by_both() {
        let mut ui = crate::Ui::new();
        let root = ui.root();
        let frame = ui.add_box(
            root,
            crate::style! { position: relative; width: 200px; height: 100px; },
        );
        let dot = ui.add_box(frame, crate::style! { position: absolute; left: calc(50% - 10px); top: 0px; width: 4px; height: 4px; });
        ui.layout(400.0, 300.0, &mut crate::layout::FixedWidthText(7.0));
        assert_eq!(ui.rect(dot).x - ui.rect(frame).x, 90.0);
    }

    #[test]
    fn brackets_and_min_max_clamp() {
        assert_eq!(
            length("calc((100% - 20px) / 2)"),
            Some(Length::PercentPlus(50.0, -10.0))
        );
        assert_eq!(length("calc(2 * (3px + 1px))"), Some(Length::Px(8.0)));
        assert_eq!(length("min(10px, 4px)"), Some(Length::Px(4.0)));
        assert_eq!(length("max(10%, 40%, 25%)"), Some(Length::Percent(40.0)));
        assert_eq!(length("clamp(10px, 2px, 30px)"), Some(Length::Px(10.0)));
        assert_eq!(length("clamp(10px, 50px, 30px)"), Some(Length::Px(30.0)));
        assert_eq!(
            length("calc(min(8px, 12px) * 2 + 50%)"),
            Some(Length::PercentPlus(50.0, 16.0))
        );
        assert_eq!(length("calc(-(4px))"), Some(Length::Px(-4.0)));
        assert_eq!(length("calc(50% - 50%)"), Some(Length::Percent(0.0)));
    }

    /// As `style!` writes them: no space inside a bracket, a squeezed sign.
    #[test]
    fn as_the_macro_writes_them() {
        let s = crate::style! { width: min(50%, 80%); left: calc((100% -20px) / 2); };
        assert_eq!(s.width, Length::Percent(50.0));
        assert_eq!(s.left, Length::PercentPlus(50.0, -10.0));
    }

    #[test]
    fn what_is_not_a_length_is_not() {
        // (which is less of a percentage and pixels depends on the box)
        assert_eq!(length("min(50%, 100px)"), None);
        assert_eq!(length("clamp(1px, 2px)"), None);
        assert_eq!(length("calc((1px + 2px)"), None);
        assert_eq!(length("calc(1px))"), None);
        assert_eq!(length("calc(foo(1px))"), None);
        assert_eq!(length("calc(10px * 10px)"), None);
        assert_eq!(length("calc(10px / 0)"), None);
        assert_eq!(length("calc(1em)"), None);
    }
}
