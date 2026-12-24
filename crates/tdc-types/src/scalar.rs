//! Scalar semantics shared by static evaluation and the reference simulator.
//!
//! F32 values are rounded to binary32 after every operation. Comparisons with NaN are false.
//! `min`/`max` return the second operand unless the first one compares strictly better.
use serde_json::{Value, json};
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    Bool(bool),
    Int(i64),
    F32(f32),
    F64(f64),
    Str(String),
}

impl Lit {
    pub fn f64(&self) -> Option<f64> {
        match self {
            Lit::F32(x) => Some(*x as f64),
            Lit::F64(x) => Some(*x),
            Lit::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
    pub fn finite(&self) -> bool {
        self.f64().is_none_or(f64::is_finite)
    }
    /// JSON form. F32 is written with its shortest decimal, so 2.2 stays 2.2.
    pub fn json(&self) -> Value {
        match self {
            Lit::Bool(b) => json!(b),
            Lit::Int(i) => json!(i),
            Lit::F32(x) if x.is_finite() => json!(x.to_string().parse::<f64>().expect("printed float parses")),
            Lit::F64(x) if x.is_finite() => json!(x),
            Lit::F32(x) => json!(x.to_string()),
            Lit::F64(x) => json!(x.to_string()),
            Lit::Str(s) => json!(s),
        }
    }
}

impl fmt::Display for Lit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lit::Str(s) => write!(f, "{}", tdc_syntax::syntax::quote(s)),
            other => write!(f, "{}", other.json()),
        }
    }
}

/// Stable role name of a primitive, used in logical paths.
pub fn role(op: &str) -> &str {
    match op {
        "+" => "add",
        "-" => "sub",
        "*" => "mul",
        "/" => "div",
        "<" => "lt",
        "<=" => "le",
        ">" => "gt",
        ">=" => "ge",
        "=" => "eq",
        "not=" => "ne",
        other => other,
    }
}

fn better<T: PartialOrd>(op: &str, a: T, b: T) -> T {
    if (op == "min" && a < b) || (op == "max" && a > b) { a } else { b }
}

fn compare<T: PartialOrd>(op: &str, a: &T, b: &T) -> Option<bool> {
    Some(match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        "=" => a == b,
        "not=" => a != b,
        _ => return None,
    })
}

fn turns(op: &str, x: f64) -> Option<f64> {
    let (f, unit) = op.split_once('-')?;
    let angle = match unit {
        "cycle" => x * std::f64::consts::TAU,
        "rad" => x,
        "deg" => x.to_radians(),
        _ => return None,
    };
    match f {
        "sin" => Some(angle.sin()),
        "cos" => Some(angle.cos()),
        _ => None,
    }
}

/// Applies a primitive. `Err` reports a violated contract such as integer overflow.
pub fn apply(op: &str, a: &[Lit]) -> Result<Lit, String> {
    use Lit::*;
    let bad = || Err(format!("`{op}` is not defined for these operands"));
    macro_rules! float {
        ($v:ident, $x:expr, $t:ty) => {{
            let x = $x;
            match (op, x.as_slice()) {
                ("+", [a, b]) => Ok($v(a + b)),
                ("-", [a, b]) => Ok($v(a - b)),
                ("*", [a, b]) => Ok($v(a * b)),
                ("/", [a, b]) => Ok($v(a / b)),
                ("mod", [a, b]) => Ok($v(a - b * (a / b).floor())),
                ("min" | "max", [a, b]) => Ok($v(better(op, *a, *b))),
                ("neg", [a]) => Ok($v(-a)),
                ("abs", [a]) => Ok($v(a.abs())),
                ("floor", [a]) => Ok($v(a.floor())),
                ("sqrt", [a]) => Ok($v(a.sqrt())),
                ("clamp", [_, lo, hi]) if lo.partial_cmp(hi).is_none_or(|o| o.is_gt()) => Err("clamp bounds are not ordered".into()),
                ("clamp", [a, lo, hi]) => Ok($v(if a < lo {
                    *lo
                } else if a > hi {
                    *hi
                } else {
                    *a
                })),
                ("f32", [a]) => Ok(F32(*a as f32)),
                ("f64", [a]) => Ok(F64(*a as f64)),
                ("int", [a]) if a.is_finite() && a.abs() < 9.2e18 => Ok(Int(*a as i64)),
                ("int", [_]) => Err("value does not fit in Int".into()),
                (_, [a]) => match turns(op, *a as f64) {
                    Some(r) => Ok($v(r as $t)),
                    None => bad(),
                },
                (_, [a, b]) => compare(op, a, b).map(Bool).map_or_else(bad, Ok),
                _ => bad(),
            }
        }};
    }
    match a {
        [Bool(c), x, y] if op == "select" => Ok(if *c { x.clone() } else { y.clone() }),
        [F32(x)] => float!(F32, [*x], f32),
        [F32(x), F32(y)] => float!(F32, [*x, *y], f32),
        [F32(x), F32(y), F32(z)] => float!(F32, [*x, *y, *z], f32),
        [F64(x)] => float!(F64, [*x], f64),
        [F64(x), F64(y)] => float!(F64, [*x, *y], f64),
        [F64(x), F64(y), F64(z)] => float!(F64, [*x, *y, *z], f64),
        [Int(x)] => match op {
            "neg" => x.checked_neg().map(Int).ok_or_else(|| "integer overflow".into()),
            "abs" => x.checked_abs().map(Int).ok_or_else(|| "integer overflow".into()),
            "f32" => Ok(F32(*x as f32)),
            "f64" => Ok(F64(*x as f64)),
            "int" => Ok(Int(*x)),
            _ => bad(),
        },
        [Int(x), Int(y)] => {
            let r = match op {
                "+" => x.checked_add(*y),
                "-" => x.checked_sub(*y),
                "*" => x.checked_mul(*y),
                "/" | "mod" if *y == 0 => return Err("division by zero".into()),
                "/" => x.checked_div_euclid(*y),
                // The remainder of MIN by -1 is zero although the quotient overflows.
                "mod" => Some(x.wrapping_rem_euclid(*y)),
                "min" | "max" => Some(better(op, *x, *y)),
                _ => return compare(op, x, y).map(Bool).map_or_else(bad, Ok),
            };
            r.map(Int).ok_or_else(|| "integer overflow".into())
        }
        [Int(x), Int(lo), Int(hi)] if op == "clamp" => {
            if lo > hi {
                return Err("clamp bounds are not ordered".into());
            }
            Ok(Int(*x.max(lo).min(hi)))
        }
        [Bool(x)] if op == "not" => Ok(Bool(!x)),
        [Bool(x), Bool(y)] => match op {
            "and" => Ok(Bool(*x && *y)),
            "or" => Ok(Bool(*x || *y)),
            _ => compare(op, x, y).map(Bool).map_or_else(bad, Ok),
        },
        [Str(x), Str(y)] => compare(op, x, y).map(Bool).map_or_else(bad, Ok),
        _ => bad(),
    }
}

/// One step of the reference one-pole follower with separate rise and fall times.
pub fn lag_step(x: f32, y: f32, attack: f32, release: f32, dt: f64) -> f32 {
    let tau = if x > y { attack } else { release } as f64;
    if tau == 0.0 {
        return x;
    }
    (x as f64 + (y as f64 - x as f64) * (-dt / tau).exp()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_and_contracts() {
        assert_eq!(apply("+", &[Lit::F32(0.1), Lit::F32(0.2)]), Ok(Lit::F32(0.1f32 + 0.2f32)));
        assert_eq!(Lit::F32(2.2).json(), json!(2.2));
        assert!(apply("+", &[Lit::Int(i64::MAX), Lit::Int(1)]).is_err());
        assert!(apply("clamp", &[Lit::F32(0.0), Lit::F32(1.0), Lit::F32(0.0)]).is_err());
        assert_eq!(apply("max", &[Lit::F32(f32::NAN), Lit::F32(1.0)]), Ok(Lit::F32(1.0)));
        assert_eq!(apply("<", &[Lit::F32(f32::NAN), Lit::F32(1.0)]), Ok(Lit::Bool(false)));
        assert!(apply("select", &[Lit::F32(1.0), Lit::F32(1.0), Lit::F32(0.0)]).is_err());
    }
}
