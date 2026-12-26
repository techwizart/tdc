//! The algebra of one primitive. Each rule holds for every value of the operands, NaN, infinities and signed zeros
//! included. There is no reassociation: it would change rounding.
use tdc_ir::ir::{Atom, Binding};
use tdc_ir::kernel::identity::{Arith, clamp_covers, neutral_left, neutral_left_int, neutral_right, neutral_right_int};
use tdc_types::scalar::{Lit, apply};

pub(crate) enum Rewrite {
    /// The result is this atom. The other operands listed here are not needed any more.
    Same { rule: &'static str, with: Atom, drops: Vec<Atom> },
    /// The operation stays and reads `with` instead of its only operand.
    Operand { rule: &'static str, with: Atom },
}

/// Equal literals, with 0.0 and -0.0 kept apart.
pub(crate) fn same_literal(a: &Lit, b: &Lit) -> bool {
    match (a, b) {
        (Lit::F32(x), Lit::F32(y)) => x.to_bits() == y.to_bits(),
        (Lit::F64(x), Lit::F64(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

fn same(a: &Atom, b: &Atom) -> bool {
    match (a, b) {
        (Atom::Val(x), Atom::Val(y)) => x == y,
        (Atom::Lit(x, _), Atom::Lit(y, _)) => same_literal(x, y),
        _ => false,
    }
}

fn arith(op: &str) -> Option<Arith> {
    Some(match op {
        "+" => Arith::Add,
        "-" => Arith::Sub,
        "*" => Arith::Mul,
        "/" => Arith::Div,
        _ => return None,
    })
}

/// `x op k` is `x`, or `k op x` is `x` when the literal is on the left.
fn neutral(op: Arith, k: &Lit, left: bool) -> bool {
    match k {
        Lit::Int(k) => (if left { neutral_left_int } else { neutral_right_int })(op, *k),
        k => k.f64().is_some_and(|k| (if left { neutral_left } else { neutral_right })(op, k)),
    }
}

fn covers(inner: (&Lit, &Lit), outer: (&Lit, &Lit)) -> bool {
    match (inner, outer) {
        ((Lit::Int(a), Lit::Int(b)), (Lit::Int(c), Lit::Int(d))) => a <= b && c <= d && clamp_covers((*a, *b), (*c, *d)),
        ((a, b), (c, d)) => match (a.f64(), b.f64(), c.f64(), d.f64()) {
            (Some(a), Some(b), Some(c), Some(d)) => a <= b && c <= d && clamp_covers((a, b), (c, d)),
            _ => false,
        },
    }
}

/// The first rule that applies to `op(a)`. `inner` gives the definition of an operand when looking through it is
/// allowed; `kept` gives it in any case, for rules whose result is that operand itself.
pub(crate) fn rewrite<'a>(
    op: &str,
    a: &[Atom],
    kept: &dyn Fn(&Atom) -> Option<&'a Binding>,
    inner: &dyn Fn(&Atom) -> Option<&'a Binding>,
) -> Option<Rewrite> {
    use tdc_ir::ir::Rhs::Prim;
    let to = |rule, with: &Atom| Some(Rewrite::Same { rule, with: with.clone(), drops: vec![] });
    let less = |rule, with: &Atom, drop: &Atom| Some(Rewrite::Same { rule, with: with.clone(), drops: vec![drop.clone()] });
    let prim = |b: Option<&'a Binding>| if let Some(Prim(op, a)) = b.map(|b| &b.rhs) { Some((op.as_str(), a.as_slice())) } else { None };
    if !a.is_empty() && a.iter().all(|x| matches!(x, Atom::Lit(..))) {
        let lits: Vec<Lit> = a.iter().filter_map(|x| if let Atom::Lit(l, _) = x { Some(l.clone()) } else { None }).collect();
        // A failed contract or a result that no document can hold stays a run-time matter.
        let r = apply(op, &lits).ok().filter(Lit::finite)?;
        return to("fold-constant", &Atom::Lit(r, None));
    }
    match (op, a) {
        (_, [x @ Atom::Val(_), Atom::Lit(k, _)]) if arith(op).is_some_and(|o| neutral(o, k, false)) => to("neutral-operand", x),
        (_, [Atom::Lit(k, _), x @ Atom::Val(_)]) if arith(op).is_some_and(|o| neutral(o, k, true)) => to("neutral-operand", x),
        ("min" | "max" | "and" | "or", [x, y]) if same(x, y) => to("same-operands", x),
        ("and", [x, Atom::Lit(Lit::Bool(true), _)] | [Atom::Lit(Lit::Bool(true), _), x]) => to("neutral-operand", x),
        ("or", [x, Atom::Lit(Lit::Bool(false), _)] | [Atom::Lit(Lit::Bool(false), _), x]) => to("neutral-operand", x),
        ("and", [x, k @ Atom::Lit(Lit::Bool(false), _)] | [k @ Atom::Lit(Lit::Bool(false), _), x]) => less("absorbing-operand", k, x),
        ("or", [x, k @ Atom::Lit(Lit::Bool(true), _)] | [k @ Atom::Lit(Lit::Bool(true), _), x]) => less("absorbing-operand", k, x),
        ("select", [Atom::Lit(Lit::Bool(c), _), x, y]) => {
            if *c {
                less("static-branch", x, y)
            } else {
                less("static-branch", y, x)
            }
        }
        ("select", [c, x, y]) if same(x, y) => less("same-branches", x, c),
        ("floor" | "abs", [x]) if prim(kept(x)).is_some_and(|p| p.0 == op) => to("idempotent", x),
        ("clamp", [x, Atom::Lit(c, _), Atom::Lit(d, _)]) => match prim(kept(x)) {
            Some(("clamp", [_, Atom::Lit(a, _), Atom::Lit(b, _)])) if covers((a, b), (c, d)) => to("idempotent", x),
            _ => None,
        },
        ("neg" | "not", [x]) => match prim(inner(x)) {
            Some((o, [y])) if o == op => to("involution", y),
            _ => None,
        },
        ("abs", [x]) => match prim(inner(x)) {
            Some(("neg", [y])) => Some(Rewrite::Operand { rule: "sign-ignored", with: y.clone() }),
            _ => None,
        },
        // Widening is exact, so narrowing back gives the first value.
        ("f32", [x]) => match prim(inner(x)) {
            Some(("f64", [y])) => to("redundant-conversion", y),
            _ => to("redundant-conversion", x),
        },
        ("f64" | "int", [x]) => to("redundant-conversion", x),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [f32; 14] =
        [0.0, -0.0, 1.0, -1.0, 0.1, -3.5, 2.0, 1e-45, -1e-45, f32::MAX, f32::MIN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

    fn equal(a: &Lit, b: &Lit) -> bool {
        same_literal(a, b) || a.f64().is_some_and(f64::is_nan) && b.f64().is_some_and(f64::is_nan)
    }

    /// Connects the proved decision with the semantics that the simulator runs.
    #[test]
    fn neutral_operands_agree_with_the_scalar_semantics() {
        let mut fired = 0;
        for op in ["+", "-", "*", "/"] {
            for k in EDGES {
                for x in EDGES {
                    for wide in [false, true] {
                        let lit = |v: f32| if wide { Lit::F64(v as f64) } else { Lit::F32(v) };
                        for left in [false, true] {
                            if neutral(arith(op).unwrap(), &lit(k), left) {
                                fired += 1;
                                let r = apply(op, &if left { [lit(k), lit(x)] } else { [lit(x), lit(k)] }).unwrap();
                                assert!(equal(&r, &lit(x)), "{op} {k} {x} left={left}: {r:?}");
                            }
                        }
                    }
                }
            }
            for k in [-1i64, 0, 1, 2, i64::MIN, i64::MAX] {
                for x in [-7i64, 0, 5, i64::MIN, i64::MAX] {
                    for left in [false, true] {
                        if neutral(arith(op).unwrap(), &Lit::Int(k), left) {
                            fired += 1;
                            let a = if left { [Lit::Int(k), Lit::Int(x)] } else { [Lit::Int(x), Lit::Int(k)] };
                            assert_eq!(apply(op, &a), Ok(Lit::Int(x)), "{op} {k} {x}");
                        }
                    }
                }
            }
        }
        // F32 and F64: +(-0.0) on both sides, -(0.0), *1 on both sides, /1. Int: +0 twice, -0, *1 twice, /1.
        assert_eq!(fired, 6 * 2 * EDGES.len() + 6 * 5);
    }

    #[test]
    fn unary_rules_and_clamps_agree_with_the_scalar_semantics() {
        let f = |op: &str, a: &[f32]| apply(op, &a.iter().map(|x| Lit::F32(*x)).collect::<Vec<_>>()).unwrap();
        let g = |op: &str, a: &Lit| apply(op, std::slice::from_ref(a)).unwrap();
        for x in EDGES {
            let v = Lit::F32(x);
            assert!(equal(&g("neg", &f("neg", &[x])), &v));
            assert!(equal(&g("abs", &f("neg", &[x])), &f("abs", &[x])));
            assert!(equal(&g("f32", &g("f64", &v)), &v));
            for op in ["abs", "floor"] {
                assert!(equal(&g(op, &f(op, &[x])), &f(op, &[x])));
            }
            for op in ["min", "max"] {
                assert!(equal(&f(op, &[x, x]), &v));
            }
            for (a, b, c, d) in
                [(0.0, 1.0, 0.0, 1.0), (-0.0, 1.0, 0.0, 2.0), (0.0, 1.0, -0.0, 1.0), (2.0, 3.0, 0.0, 9.0), (0.0, 9.0, 1.0, 2.0)]
            {
                if covers((&Lit::F32(a), &Lit::F32(b)), (&Lit::F32(c), &Lit::F32(d))) {
                    let once = f("clamp", &[x, a, b]);
                    let twice = apply("clamp", &[once.clone(), Lit::F32(c), Lit::F32(d)]).unwrap();
                    assert!(equal(&twice, &once), "{x} {a} {b} {c} {d}");
                }
            }
        }
        assert!(!covers((&Lit::F32(0.0), &Lit::F32(9.0)), (&Lit::F32(1.0), &Lit::F32(2.0))));
    }
}
