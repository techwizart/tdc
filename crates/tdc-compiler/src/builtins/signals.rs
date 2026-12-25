//! Signals over time: smoothing, change of the time domain, and values read from channels and streams.
use super::{Call, Use};
use crate::check::Checker;
use crate::elab::{Elab, Label, V};
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

pub(super) fn lag(c: &mut Checker, x: &Call) -> Res<Expr> {
    let input = c.want(x.pos[0], &Ty::sig(Ty::F32))?;
    let mut kw = vec![];
    for (k, _, v) in &x.kw {
        let t = if *k == "key" { Ty::Str } else { Ty::Unit(Dim::Seconds) };
        kw.push((k.to_string(), c.want_static(v, &t, "a lag setting")?));
    }
    if let Some(k) = ["attack", "release"].iter().find(|k| !kw.iter().any(|x| x.0 == **k)) {
        return Err(x.form.error("E211", format!("`lag` needs `:{k}`")));
    }
    x.with_options(c, vec![input], kw, Ty::sig(Ty::F32))
}

pub(super) fn eval_lag(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    let at = &x.form.origin;
    let (mut attack, mut release) = (0.0, 0.0);
    let mut key = None;
    for (k, o) in x.kw {
        let v = e.at(k.clone(), |e| e.eval(o, env))?;
        match (k.as_str(), &v) {
            ("key", _) => key = Some(e.text(&v, o)?),
            (_, V::Qty(Dim::Seconds, t)) if *t >= 0.0 && t.is_finite() => *(if k == "release" { &mut release } else { &mut attack }) = *t,
            _ => return e.fail("E210", format!("`:{k}` must be a finite, non-negative time"), &o.origin),
        }
    }
    let input = e.atom(&x.v[0], &x.args[0])?;
    let id = match e.named(key.as_deref(), "lag") {
        Label::Exact(p) => p,
        Label::Role { base, role, .. } => format!("{base}/{role}"),
    };
    let ty = &x.form.ty;
    let zero = Atom::Lit(Lit::F32(0.0), None);
    let cell = StateCell { id: id.clone(), ty: ty.clone(), init: zero, next: None, implicit: true, origin: at.clone() };
    let state = e.state(cell, at)?;
    let effects = vec!["ReadState".into(), "WriteNext".into(), "ReadTime".into()];
    Ok(V::Dyn(e.emit(Rhs::Lag { state, input, attack, release }, ty.clone(), effects, Label::Exact(id), at)?))
}

pub(super) fn resample(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer(x.pos[0], None)?;
    let Ty::Sig(t, _) = &e.ty else { return Err(x.pos[0].error("E210", format!("`resample` takes a signal, found {}", e.ty))) };
    let word = |k: &str| x.kw.iter().find(|x| x.0 == k).and_then(|x| x.2.kw());
    let (Some(to), Some(policy)) = (word("to"), word("policy")) else {
        return Err(x.form.error("E210", "changing the time domain needs `:to :domain` and an explicit `:policy`"));
    };
    if !["hold", "mean", "last"].contains(&policy) {
        return Err(x.form.error("E210", format!("unknown resampling policy `:{policy}`; use :hold, :mean or :last")));
    }
    let t = Ty::Sig(t.clone(), to.into());
    with_policy(c, x, e, policy, t)
}

pub(super) fn reduce(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer(x.pos[0], None)?;
    let Ty::Stream(t) = &e.ty else {
        return Err(x.pos[0].locate(Diagnostic::error("E210", "`reduce` aggregates a stream").types("(Stream T)", &e.ty)));
    };
    let Some(policy) = x.kw.first().and_then(|k| k.2.kw()).filter(|p| ["mean", "last", "max", "rms"].contains(p)) else {
        return Err(x.form.error("E210", "a stream needs an explicit `:policy` (:mean, :last, :max or :rms)"));
    };
    let t = Ty::Sig(t.clone(), FRAME.into());
    with_policy(c, x, e, policy, t)
}

fn with_policy(c: &Checker, x: &Call, e: Expr, policy: &str, t: Ty) -> Res<Expr> {
    let p = c.expr(x.form, Kind::Kw(policy.into()), Ty::Kw);
    x.with_options(c, vec![e], vec![("policy".into(), p)], t)
}

/// `resample` and `reduce`: one primitive for each policy.
pub(super) fn eval_policy(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    let at = &x.form.origin;
    let V::Kw(p) = e.eval(&x.kw[0].1, env)? else { return e.fail("E210", "a policy is a keyword", at) };
    let a = e.atom(&x.v[0], &x.args[0])?;
    let label = e.role(x.name);
    let rhs = Rhs::Prim(format!("{}-{p}", x.name), vec![a]);
    Ok(V::Dyn(e.emit(rhs, x.form.ty.clone(), vec!["ReadTime".into()], label, at)?))
}

pub(super) fn channel(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want(x.pos[0], &Ty::Fam("CHOP".into()))?;
    let k = c.infer(x.pos[1], None)?;
    if !matches!(k.ty, Ty::Int | Ty::Str) {
        return Err(x.pos[1].locate(Diagnostic::error("E210", "a channel is selected by name or index").types("Str or Int", &k.ty)));
    }
    x.done(c, vec![e, k], Ty::Channel(Box::new(Ty::F32)))
}

pub(super) fn eval_channel(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let o = x.operator(e, 0)?;
    let k = e.lit(&x.v[1], &x.args[1])?;
    let label = e.role("channel");
    let rhs = Rhs::Prim("channel".into(), vec![Atom::Val(o), Atom::Lit(k, None)]);
    Ok(V::Dyn(e.emit(rhs, Ty::sig(Ty::F32), vec![], label, &x.form.origin)?))
}
