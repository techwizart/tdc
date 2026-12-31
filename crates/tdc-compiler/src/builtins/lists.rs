//! Collections whose membership is known at build time.
use super::{Call, Use};
use crate::check::Checker;
use crate::elab::{Elab, Label, V};
use std::rc::Rc;
use tdc_ir::ir::escape;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Origin, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

fn list(t: Ty) -> Ty {
    Ty::List(Box::new(t))
}

/// A collection with the type of its items.
fn collection(c: &mut Checker, s: &Syn) -> Res<(Expr, Ty)> {
    let xs = c.static_list(s, "a collection")?;
    let Ty::List(item) = xs.ty.clone() else { unreachable!("static_list returns lists") };
    Ok((xs, *item))
}

fn result_of(f: &Expr) -> Ty {
    if let Ty::Fn(_, r) = &f.ty { (**r).clone() } else { unreachable!("callback returns functions") }
}

/// Stable label of a collection item, taken from its data rather than its position.
fn item_key(e: &mut Elab, v: &V, i: usize, at: &Rc<Origin>) -> String {
    let text = match v.peel() {
        V::Lit(l) => Some(l.to_string()),
        V::Kw(k) => Some(k.clone()),
        V::Dyn(d) | V::Port(d, _) | V::Ref(d) | V::Direct(d) => match &e.labels[d] {
            Label::Exact(p) => Some(p.rsplit('/').next().unwrap_or(p).to_string()),
            Label::Role { base, role, pos, .. } => Some(format!("{base}/{role}@{pos}")),
        },
        V::Rec(r) => ["key", "id", "name", "first"].iter().find_map(|k| r.get(*k).cloned()).map(|x| item_key(e, &x, i, at)),
        _ => None,
    };
    text.unwrap_or_else(|| {
        e.warnings.push(
            *Diagnostic::warning("W312", "collection items have no key field; derived values are identified by position").at(&at.span),
        );
        format!("#{i}")
    })
}

/// Calls the function of `x`, its first operand, inside the place of item `v`.
fn on_item(e: &mut Elab, x: &Use, i: usize, v: &V, args: Vec<V>) -> Res<V> {
    let at = &x.form.origin;
    let k = item_key(e, v, i, at);
    e.at(format!("[{}]", escape(&k)), |e| e.apply(&x.v[0], args, at))
}

fn each(e: &mut Elab, x: &Use, items: &[V]) -> Res<Vec<V>> {
    items.iter().enumerate().map(|(i, v)| on_item(e, x, i, v, vec![v.clone()])).collect()
}

pub(super) fn range(c: &mut Checker, x: &Call) -> Res<Expr> {
    let v = x.pos.iter().map(|a| c.want_static(a, &Ty::Int, "a range bound")).collect::<Res<_>>()?;
    x.done(c, v, list(Ty::Int))
}

pub(super) fn eval_range(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (lo, hi) = if x.v.len() == 1 { (0, x.int(e, 0)?) } else { (x.int(e, 0)?, x.int(e, 1)?) };
    let n = hi.checked_sub(lo).unwrap_or(i64::MAX).max(0) as usize;
    e.steps = e.steps.saturating_add(n);
    e.step(&x.form.origin)?;
    Ok(V::List((lo..hi).map(|i| V::Lit(Lit::Int(i))).collect()))
}

pub(super) fn map(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (xs, item) = collection(c, x.pos[1])?;
    let want = if let Some(Ty::List(t)) = x.hint { Some(&**t) } else { None };
    let f = c.callback(x.pos[0], &[item], want)?;
    let t = list(result_of(&f));
    x.done(c, vec![f, xs], t)
}

pub(super) fn eval_map(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let xs = x.list(1)?;
    Ok(V::List(each(e, &x, &xs)?))
}

/// Refuses what a function gives for an item.
fn refused<T>(f: &Syn, m: &str, want: &str, found: &Ty) -> Res<T> {
    Err(f.locate(Diagnostic::error(if found.is_static() { "E210" } else { "E221" }, m).types(want, found)))
}

pub(super) fn filter(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (xs, item) = collection(c, x.pos[1])?;
    let f = c.callback(x.pos[0], std::slice::from_ref(&item), Some(&Ty::Bool))?;
    let r = result_of(&f).plain();
    if r != Ty::Bool {
        return refused(x.pos[0], "a filter condition is a static Bool", "Bool", &r);
    }
    x.done(c, vec![f, xs], list(item))
}

pub(super) fn eval_filter(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let xs = x.list(1)?;
    let keep = each(e, &x, &xs)?;
    let kept = xs.into_iter().zip(keep).filter(|(_, k)| matches!(k.peel(), V::Lit(Lit::Bool(true))));
    Ok(V::List(kept.map(|x| x.0).collect()))
}

pub(super) fn sort_by(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (xs, item) = collection(c, x.pos[1])?;
    let f = c.callback(x.pos[0], std::slice::from_ref(&item), None)?;
    let r = result_of(&f).plain();
    if !matches!(r, Ty::Int | Ty::F32 | Ty::F64 | Ty::Str) {
        return refused(x.pos[0], "a sort key is a static number or Str", "number or Str", &r);
    }
    x.done(c, vec![f, xs], list(item))
}

pub(super) fn eval_sort_by(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let xs = x.list(1)?;
    let ks = each(e, &x, &xs)?;
    let mut rows: Vec<(Lit, V)> = ks.iter().zip(xs).map(|(k, v)| Ok((e.lit(k, &x.args[0])?, v))).collect::<Res<_>>()?;
    rows.sort_by(|a, b| match (&a.0, &b.0) {
        (Lit::Int(x), Lit::Int(y)) => x.cmp(y),
        (Lit::Str(x), Lit::Str(y)) => x.cmp(y),
        (x, y) => x.f64().unwrap_or(0.0).total_cmp(&y.f64().unwrap_or(0.0)),
    });
    Ok(V::List(rows.into_iter().map(|r| r.1).collect()))
}

pub(super) fn fold(c: &mut Checker, x: &Call) -> Res<Expr> {
    let step = x.pos[0];
    let changes = |acc: &Ty, r: &Ty| step.locate(Diagnostic::error("E210", "the fold step changes the accumulator type").types(acc, r));
    let (xs, item) = collection(c, x.pos[2])?;
    let init = c.infer(x.pos[1], x.hint)?;
    let mut acc = init.ty.clone();
    let mut f = c.callback(step, &[acc.clone(), item.clone()], Some(&acc))?;
    let r = result_of(&f).plain();
    if !c.fits(&r, &acc) {
        // A static seed may become a signal in the first step.
        acc = c.join(&acc, &r).ok_or_else(|| changes(&acc, &r))?;
        f = c.callback(step, &[acc.clone(), item], Some(&acc))?;
        let r = result_of(&f).plain();
        if !c.fits(&r, &acc) {
            return Err(changes(&acc, &r));
        }
    }
    x.done(c, vec![f, init, xs], acc)
}

pub(super) fn eval_fold(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let mut acc = x.v[1].clone();
    for (i, v) in x.list(2)?.into_iter().enumerate() {
        acc = on_item(e, &x, i, &v, vec![acc, v.clone()])?;
    }
    Ok(acc)
}

pub(super) fn zip(c: &mut Checker, x: &Call) -> Res<Expr> {
    let ((a, p), (b, q)) = (collection(c, x.pos[0])?, collection(c, x.pos[1])?);
    x.done(c, vec![a, b], list(Ty::Rec([("first".to_string(), p), ("second".to_string(), q)].into())))
}

pub(super) fn eval_zip(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (a, b) = (x.list(0)?, x.list(1)?);
    if a.len() != b.len() {
        let m = format!("`zip` needs lists of equal length, found {} and {}", a.len(), b.len());
        return e.fail("E313", m, &x.form.origin);
    }
    let pair = |(x, y)| V::Rec([("first".to_string(), x), ("second".to_string(), y)].into());
    Ok(V::List(a.into_iter().zip(b).map(pair).collect()))
}

pub(super) fn concat(c: &mut Checker, x: &Call) -> Res<Expr> {
    let mut all: Option<Ty> = None;
    let mut v = vec![];
    for a in &x.pos {
        let e = c.infer(a, x.hint.or(all.as_ref()))?;
        let Ty::List(i) = &e.ty else {
            return Err(a.locate(Diagnostic::error("E210", "`concat` joins lists").types("(List T)", &e.ty)));
        };
        all = Some(match &all {
            Some(Ty::List(u)) => {
                list(c.join(u, i).ok_or_else(|| a.locate(Diagnostic::error("E210", "lists hold different types").types(u, i)))?)
            }
            _ => e.ty.clone(),
        });
        v.push(e);
    }
    x.done(c, v, all.expect("at least one list"))
}

pub(super) fn eval_concat(_: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let mut out = vec![];
    for i in 0..x.v.len() {
        out.extend(x.list(i)?);
    }
    Ok(V::List(out))
}

pub(super) fn reverse(c: &mut Checker, x: &Call) -> Res<Expr> {
    let xs = c.static_list(x.pos[0], "a collection")?;
    let t = xs.ty.clone();
    x.done(c, vec![xs], t)
}

pub(super) fn eval_reverse(_: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::List(x.list(0)?.into_iter().rev().collect()))
}

pub(super) fn count(c: &mut Checker, x: &Call) -> Res<Expr> {
    let xs = c.static_list(x.pos[0], "a collection")?;
    x.done(c, vec![xs], Ty::Int)
}

pub(super) fn eval_count(_: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Lit(Lit::Int(x.list(0)?.len() as i64)))
}

pub(super) fn at(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (xs, item) = collection(c, x.pos[0])?;
    let i = c.want_static(x.pos[1], &Ty::Int, "an index")?;
    x.done(c, vec![xs, i], item)
}

pub(super) fn eval_at(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (xs, i) = (x.list(0)?, x.int(e, 1)?);
    match usize::try_from(i).ok().and_then(|i| xs.get(i)) {
        Some(v) => Ok(v.clone()),
        None => e.fail("E313", format!("index {i} is outside a collection of {} items", xs.len()), &x.form.origin),
    }
}

/// `(vec a b)` is the list `[a b]` with a fixed length, so no call of it is left for the elaborator.
pub(super) fn vec(c: &mut Checker, x: &Call) -> Res<Expr> {
    let items: Vec<Syn> = x.pos.iter().map(|s| (*s).clone()).collect();
    let n = items.len() as u32;
    let mut e = c.infer(&x.form.with(Node::Vector(items)), None)?;
    if let Ty::List(t) = e.ty {
        e.ty = Ty::Vec(n, t);
    }
    Ok(e)
}

pub(super) fn eval_vec(_: &mut Elab, _: Use, _: &mut Vec<V>) -> Res<V> {
    unreachable!("the checker gives a list")
}
