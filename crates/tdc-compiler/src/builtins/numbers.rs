//! Arithmetic, comparison, logic and conversion of scalars and scalar signals, and `str`.
use super::{Call, Use};
use crate::check::{Checker, is_literal};
use crate::elab::{Elab, V};
use std::rc::Rc;
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Origin, Syn};
use tdc_types::scalar::{Lit, apply, role};
use tdc_types::types::*;

fn in_domain(t: Ty, domain: Option<String>) -> Ty {
    match domain {
        Some(d) => Ty::Sig(Box::new(t), d),
        None => t,
    }
}

/// Types a homogeneous numeric operation: one scalar type, one time domain.
fn numeric(c: &mut Checker, args: &[&Syn], hint: Option<&Ty>) -> Res<(Vec<Expr>, Ty, Option<String>)> {
    let mut out: Vec<Option<Expr>> = args.iter().map(|_| None).collect();
    let mut base: Option<Ty> = None;
    let mut domain: Option<String> = None;
    for (i, a) in args.iter().enumerate().filter(|(_, a)| !is_literal(a)) {
        let e = c.infer(a, hint)?;
        let t = match &e.ty {
            Ty::Sig(t, d) => {
                if let Some(x) = domain.replace(d.clone())
                    && x != *d
                {
                    let d = Diagnostic::error("E210", "signals of different time domains need an explicit `resample`").types(x, d);
                    return Err(a.locate(d));
                }
                (**t).clone()
            }
            Ty::Channel(t) => {
                domain.get_or_insert_with(|| FRAME.into());
                (**t).clone()
            }
            t => t.clone(),
        };
        if !t.numeric() && !matches!(t, Ty::Unit(_)) {
            return Err(a.locate(Diagnostic::error("E210", format!("expected a number, found {}", e.ty)).types("number", &e.ty)));
        }
        if let Some(b) = &base
            && *b != t
        {
            return Err(
                a.locate(Diagnostic::error("E210", format!("operands have different types {b} and {t}; convert explicitly")).types(b, &t))
            );
        }
        base = Some(t);
        out[i] = Some(e);
    }
    let hint = hint.map(|t| if let Ty::Sig(t, _) = t { &**t } else { t }).filter(|t| t.numeric());
    let base =
        base.or_else(|| hint.cloned()).unwrap_or(if args.iter().any(|a| matches!(a.node, Node::Dec(..))) { Ty::F32 } else { Ty::Int });
    for (i, a) in args.iter().enumerate().filter(|(_, a)| is_literal(a)) {
        if matches!(base, Ty::Unit(_)) {
            return Err(
                a.locate(Diagnostic::error("E210", format!("a plain number cannot be combined with {base}")).types(&base, "number"))
            );
        }
        let e = c.infer(a, Some(&base))?;
        if e.ty != base {
            return Err(a.locate(Diagnostic::error("E210", format!("expected {base}, found {}", e.ty)).types(&base, &e.ty)));
        }
        out[i] = Some(e);
    }
    Ok((out.into_iter().map(|e| e.expect("every operand typed")).collect(), base, domain))
}

pub(super) fn arithmetic(c: &mut Checker, x: &Call) -> Res<Expr> {
    let name = x.name;
    // A quantity may be scaled by a plain number.
    if matches!(name, "*" | "/") && x.pos.len() == 2 && !is_literal(x.pos[0]) {
        let q = c.infer(x.pos[0], None)?;
        if let Ty::Unit(_) = q.ty {
            let k = c.want(x.pos[1], &Ty::F32)?;
            let t = q.ty.clone();
            return x.done(c, vec![q, k], t);
        }
    }
    let (v, t, d) = numeric(c, &x.pos, x.hint)?;
    if matches!(t, Ty::Unit(_)) && matches!(name, "*" | "/" | "mod") {
        return Err(x.form.error("E210", format!("`{name}` is not defined between two quantities")));
    }
    if matches!(name, "/" | "mod") && matches!(v[1].kind, Kind::Int(0) | Kind::F32(0.0) | Kind::F64(0.0)) {
        return Err(x.pos[1].error("E212", "division by a static zero"));
    }
    x.done(c, v, in_domain(t, d))
}

pub(super) fn number(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (v, t, d) = numeric(c, &x.pos, x.hint)?;
    x.done(c, v, in_domain(t, d))
}

pub(super) fn floating(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (v, t, d) = numeric(c, &x.pos, x.hint)?;
    if !matches!(t, Ty::F32 | Ty::F64) {
        return Err(x.pos[0].locate(Diagnostic::error("E210", format!("`{}` needs a floating-point value", x.name)).types("F32", &t)));
    }
    x.done(c, v, in_domain(t, d))
}

/// Trigonometric functions name their unit; a quantity of that unit is also accepted.
pub(super) fn trigonometric(c: &mut Checker, x: &Call) -> Res<Expr> {
    let unit = match &x.name[4..] {
        "cycle" => Dim::Cycles,
        "rad" => Dim::Radians,
        _ => Dim::Degrees,
    };
    if !is_literal(x.pos[0]) {
        let e = c.infer(x.pos[0], Some(&Ty::F32))?;
        if let Ty::Unit(d) = e.ty {
            if d != unit {
                let d = Diagnostic::error("E210", format!("`{}` takes {}", x.name, unit.name())).types(Ty::Unit(unit), Ty::Unit(d));
                return Err(x.pos[0].locate(d));
            }
            return x.done(c, vec![e], Ty::F32);
        }
    }
    floating(c, x)
}

pub(super) fn order(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (v, _, d) = numeric(c, &x.pos, None)?;
    x.done(c, v, in_domain(Ty::Bool, d))
}

pub(super) fn equality(c: &mut Checker, x: &Call) -> Res<Expr> {
    let a = c.infer(x.pos[0], None)?;
    if matches!(a.ty, Ty::Str | Ty::Kw | Ty::Bool) {
        let t = a.ty.clone();
        let b = c.want(x.pos[1], &t)?;
        return x.done(c, vec![a, b], Ty::Bool);
    }
    order(c, x)
}

pub(super) fn logic(c: &mut Checker, x: &Call) -> Res<Expr> {
    let mut v = vec![];
    let mut domain = None;
    for a in &x.pos {
        let e = c.infer(a, None)?;
        match &e.ty {
            Ty::Bool => {}
            Ty::Sig(t, d) if **t == Ty::Bool && domain.as_ref().is_none_or(|o| o == d) => domain = Some(d.clone()),
            t => return Err(a.locate(Diagnostic::error("E210", format!("expected Bool, found {t}")).types("Bool", t))),
        }
        v.push(e);
    }
    x.done(c, v, in_domain(Ty::Bool, domain))
}

pub(super) fn select(c: &mut Checker, x: &Call) -> Res<Expr> {
    let m = c.want(x.pos[0], &Ty::sig(Ty::Bool))?;
    let (mut v, t, d) = numeric(c, &x.pos[1..], x.hint)?;
    if d.as_deref().is_some_and(|d| d != FRAME) {
        return Err(x.form.error("E210", "`select` works in the frame domain"));
    }
    v.insert(0, m);
    x.done(c, v, Ty::sig(t))
}

pub(super) fn conversion(c: &mut Checker, x: &Call) -> Res<Expr> {
    let to = match x.name {
        "f32" => Ty::F32,
        "f64" => Ty::F64,
        _ => Ty::Int,
    };
    // A number that stands there itself is read with all its digits.
    let hint = (to == Ty::F64).then_some(&to);
    let (v, _, d) = numeric(c, &x.pos, hint)?;
    x.done(c, v, in_domain(to, d))
}

pub(super) fn text(c: &mut Checker, x: &Call) -> Res<Expr> {
    let v = x.pos.iter().map(|a| {
        let e = c.infer(a, None)?;
        match e.ty {
            Ty::Str | Ty::Int | Ty::Kw | Ty::F32 | Ty::F64 | Ty::Bool => Ok(e),
            ref t => Err(a.locate(
                Diagnostic::error(if t.is_static() { "E210" } else { "E221" }, format!("`str` joins static values, found {t}"))
                    .types("static scalar", t),
            )),
        }
    });
    let v = v.collect::<Res<_>>()?;
    x.done(c, v, Ty::Str)
}

fn prim(e: &mut Elab, op: &str, args: Vec<(V, &Expr)>, ty: &Ty, at: &Rc<Origin>) -> Res<V> {
    let dynamic = args.iter().any(|a| matches!(a.0, V::Dyn(_) | V::Port(..)));
    if !dynamic {
        return fold_constants(e, op, &args, ty, at);
    }
    let atoms = args.iter().map(|(v, x)| e.atom(v, x)).collect::<Res<Vec<_>>>()?;
    // A contract that static operands already violate is an error even if another operand is a signal.
    match (op, atoms.as_slice()) {
        ("/" | "mod", [_, Atom::Lit(d, _)]) if d.f64() == Some(0.0) => return e.fail("E212", "division by a static zero", at),
        ("clamp", [_, Atom::Lit(lo, _), Atom::Lit(hi, _)]) if lo.f64() > hi.f64() => {
            return e.fail("E212", "clamp bounds are not ordered", at);
        }
        _ => {}
    }
    let label = e.role(role(op));
    Ok(V::Dyn(e.emit(Rhs::Prim(op.into(), atoms), ty.clone(), vec![], label, at)?))
}

fn fold_constants(e: &Elab, op: &str, args: &[(V, &Expr)], ty: &Ty, at: &Rc<Origin>) -> Res<V> {
    let lits = args.iter().map(|(v, x)| match v {
        V::Lit(l) => Ok(l.clone()),
        V::Kw(k) => Ok(Lit::Str(k.clone())),
        V::Qty(_, x) => Ok(Lit::F32(*x)),
        _ => e.fail("E210", format!("`{op}` is not defined for {}", x.ty), at),
    });
    let l = match apply(op, &lits.collect::<Res<Vec<_>>>()?) {
        Ok(l) if l.finite() => l,
        Ok(l) => return e.fail("E212", format!("`{op}` produces the non-finite value {l}"), at),
        Err(m) => return e.fail("E212", m, at),
    };
    Ok(match args.first().map(|a| &a.0) {
        Some(V::Qty(d, _)) if matches!(ty, Ty::Unit(_)) => V::Qty(*d, l.f64().expect("quantities are numbers") as f32),
        _ => V::Lit(l),
    })
}

pub(super) fn primitive(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    prim(e, x.name, x.v.into_iter().zip(x.args).collect(), &x.form.ty, &x.form.origin)
}

/// Combines the operands two by two, from the left.
pub(super) fn fold_operands(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (ty, at) = (&x.form.ty, &x.form.origin);
    if x.name == "-" && x.v.len() == 1 {
        return prim(e, "neg", vec![(x.v[0].clone(), &x.args[0])], ty, at);
    }
    let last = x.v.len() - 1;
    let mut acc = x.v[0].clone();
    for (i, v) in x.v.iter().enumerate().skip(1) {
        let first = if i == 1 { &x.args[0] } else { x.form };
        let pair = vec![(acc, first), (v.clone(), &x.args[i])];
        acc = if i == last { prim(e, x.name, pair, ty, at)? } else { e.at(format!("fold{i}"), |e| prim(e, x.name, pair, ty, at))? };
    }
    Ok(acc)
}

pub(super) fn eval_text(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let mut s = String::new();
    for (v, a) in x.v.iter().zip(x.args) {
        match e.lit(v, a)? {
            Lit::Str(t) => s += &t,
            l => s += &l.to_string(),
        }
    }
    Ok(V::Lit(Lit::Str(s)))
}
