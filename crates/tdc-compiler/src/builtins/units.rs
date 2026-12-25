//! Quantities with a unit and their conversion.
use super::{Call, Use};
use crate::check::Checker;
use crate::elab::{Elab, V};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

fn unit(name: &str) -> Dim {
    Dim::ALL.iter().find(|d| d.0 == name).expect("listed").1
}

pub(super) fn quantity(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want_static(x.pos[0], &Ty::F32, "a quantity")?;
    x.done(c, vec![e], Ty::Unit(unit(x.name)))
}

pub(super) fn eval_quantity(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Qty(unit(x.name), e.lit(&x.v[0], &x.args[0])?.f64().unwrap_or(0.0) as f32))
}

/// The operand of a conversion with its unit.
fn operand(c: &mut Checker, x: &Call) -> Res<(Expr, Dim)> {
    let e = c.infer(x.pos[0], None)?;
    let Ty::Unit(d) = e.ty else {
        let d = Diagnostic::error("E210", format!("`{}` converts a quantity", x.name)).types("quantity", &e.ty);
        return Err(x.pos[0].locate(d));
    };
    Ok((e, d))
}

fn refused<T>(x: &Call, from: Dim, to: Dim) -> Res<T> {
    let d = Diagnostic::error("E210", format!("{} cannot be converted by `{}`", from.name(), x.name));
    Err(x.pos[0].locate(d.types(Ty::Unit(to), Ty::Unit(from))))
}

fn value(e: &Elab, x: &Use) -> Res<(Dim, f32)> {
    match x.v[0] {
        V::Qty(d, n) => Ok((d, n)),
        _ => e.fail("E210", "expected a quantity", &x.form.origin),
    }
}

pub(super) fn magnitude(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (e, _) = operand(c, x)?;
    x.done(c, vec![e], Ty::F32)
}

pub(super) fn eval_magnitude(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Lit(Lit::F32(value(e, &x)?.1)))
}

pub(super) fn to_seconds(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (e, d) = operand(c, x)?;
    let mut kw = vec![];
    if let Some((_, _, r)) = x.kw.first() {
        kw.push(("rate".to_string(), c.want_static(r, &Ty::Unit(Dim::Hz), "a rate")?));
    }
    if matches!(d, Dim::Frames | Dim::Samples) && kw.is_empty() {
        return Err(x.form.error("E210", format!("converting {} to seconds needs `:rate (hz ...)`", d.name())));
    }
    if !matches!(d, Dim::Seconds | Dim::Frames | Dim::Samples) {
        return refused(x, d, Dim::Seconds);
    }
    x.with_options(c, vec![e], kw, Ty::Unit(Dim::Seconds))
}

pub(super) fn eval_to_seconds(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    let (from, n) = value(e, &x)?;
    let Some((_, rate)) = x.kw.first().filter(|_| from != Dim::Seconds) else { return Ok(V::Qty(Dim::Seconds, n)) };
    match e.eval(rate, env)? {
        V::Qty(Dim::Hz, r) if r > 0.0 => Ok(V::Qty(Dim::Seconds, (n as f64 / r as f64) as f32)),
        _ => e.fail("E313", "a conversion rate must be positive", &x.form.origin),
    }
}

fn angle(name: &str) -> Dim {
    match name {
        "to-radians" => Dim::Radians,
        "to-degrees" => Dim::Degrees,
        _ => Dim::Cycles,
    }
}

pub(super) fn to_angle(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (e, d) = operand(c, x)?;
    let to = angle(x.name);
    if !matches!(d, Dim::Degrees | Dim::Radians | Dim::Cycles) {
        return refused(x, d, to);
    }
    x.done(c, vec![e], Ty::Unit(to))
}

pub(super) fn eval_to_angle(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (from, n) = value(e, &x)?;
    let to = angle(x.name);
    if from == to {
        return Ok(V::Qty(to, n));
    }
    let per_turn = |d: Dim| match d {
        Dim::Degrees => 360.0,
        Dim::Radians => std::f64::consts::TAU,
        _ => 1.0,
    };
    Ok(V::Qty(to, (n as f64 / per_turn(from) * per_turn(to)) as f32))
}
