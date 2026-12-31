//! Operators as values: outputs, references, images, operators outside the program, values that a parameter takes, and what the catalog says.
use super::{Call, Use};
use crate::check::Checker;
use crate::elab::{Elab, Label, V};
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

fn any_op() -> Ty {
    Ty::Fam("OP".into())
}

fn string(s: &str) -> V {
    V::Lit(Lit::Str(s.into()))
}

pub(super) fn port(c: &mut Checker, x: &Call) -> Res<Expr> {
    let o = c.infer(x.pos[0], None)?;
    let i = c.want_static(x.pos[1], &Ty::Int, "an output index")?;
    let f = match &o.ty {
        // The connectors of a component can only be wired; code cannot read them.
        Ty::Op(class) => c.target.outlet(class, 0).filter(|_| c.target.tox(class).is_none()).unwrap_or("OP").into(),
        // All outputs of other operators have the family of the operator.
        Ty::Fam(f) => {
            if f == "COMP" {
                "OP".into()
            } else {
                f.clone()
            }
        }
        t => return Err(x.pos[0].locate(Diagnostic::error("E210", "`port` selects an output of an operator").types("operator", t))),
    };
    x.done(c, vec![o, i], Ty::Fam(f))
}

pub(super) fn eval_port(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let n = x.operator(e, 0)?;
    let i = x.int(e, 1)?;
    let class = if let Ty::Op(c) = &x.args[0].ty { c.as_str() } else { "" };
    let known = e.target.outputs(class).map(i64::from);
    let Some(out) = u32::try_from(i).ok().filter(|_| known.is_none_or(|k| i < k)) else {
        let m =
            known.map_or_else(|| format!("no operator has an output {i}"), |k| format!("{class} has {k} output(s); index {i} is invalid"));
        return e.fail("E320", m, &x.form.origin);
    };
    if i > 0 && known.is_none() && !class.is_empty() {
        let m = format!("whether {class} has an output {i} is not known");
        e.warnings.push(*Diagnostic::warning("W312", m).at(&x.form.origin.span));
    }
    Ok(V::Port(n, out))
}

pub(super) fn reference(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer_raw(x.pos[0], None)?;
    let t = match &e.ty {
        Ty::Op(k) | Ty::Fam(k) => Ty::Ref(k.clone()),
        Ty::Comp { class, custom, own, value } => match &**value {
            // Both stay possible until the place that uses it is known.
            Ty::Op(k) | Ty::Fam(k) => {
                Ty::Comp { class: class.clone(), custom: *custom, own: own.clone(), value: Box::new(Ty::Ref(k.clone())) }
            }
            Ty::Ref(_) => return Ok(e),
            _ => return Ok(c.component_of(e, x.form)),
        },
        Ty::Ref(_) => return Ok(e),
        t => {
            let word = x.form.head().map_or(x.name, |n| &n.text);
            return Err(x.pos[0].locate(Diagnostic::error("E210", format!("`{word}` takes an operator")).types("operator", t)));
        }
    };
    x.done(c, vec![e], t)
}

pub(super) fn eval_reference(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    let a = &x.args[0];
    Ok(match e.raw_arg(0, a, env)? {
        V::Comp(home, v) => V::Comp(home, Box::new(V::Ref(e.op_of(&v, a)?))),
        v => V::Ref(e.op_of(&v, a)?),
    })
}

/// `(direct x)` is `(ref x)` with a mark for `lower::components`: no border leads it.
pub(super) fn direct(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = reference(c, &Call { form: x.form, name: "ref", pos: x.pos.clone(), kw: vec![], hint: None })?;
    let t = e.ty.clone();
    x.done(c, vec![e], t)
}

pub(super) fn eval_direct(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    // Without a place of its own, so that `ref` and `direct` give what is in them the same name.
    let v = e.eval(&x.args[0], env)?;
    let id = if let V::Direct(i) = v.peel() { *i } else { e.op_of(&v, &x.args[0])? };
    if e.bindings.iter().any(|b| b.id == id && matches!(b.rhs, Rhs::External(_))) {
        let m = "`direct` takes an operator of the program, and this one stands outside of it";
        let fix = "write `(ref (external ...))`";
        return e.fail("E210", m, &x.form.origin).map_err(|d: Box<Diagnostic>| d.fix(fix, None));
    }
    Ok(match v {
        V::Comp(home, _) => V::Comp(home, Box::new(V::Direct(id))),
        _ => V::Direct(id),
    })
}

/// References to components instead of what they give. The checker makes this call, a program cannot write it.
pub(crate) fn component(e: &mut Elab, arg: &Expr, form: &Expr, env: &mut Vec<V>) -> Res<V> {
    let one = |e: &mut Elab, v: V| match v {
        V::Comp(home, v) => e.home(&home).map(if let V::Direct(_) = *v { V::Direct } else { V::Ref }),
        _ => e.fail("E210", "this value does not come from a component", &form.origin),
    };
    match e.raw_arg(0, arg, env)? {
        V::List(all) => Ok(V::List(all.into_iter().map(|v| one(e, v)).collect::<Res<_>>()?)),
        v => one(e, v),
    }
}

/// The controls of a component that is meant itself.
pub(crate) fn own_of(e: &Expr) -> Own {
    match &e.kind {
        Kind::Builtin("component", v, _) => match &v[0].ty {
            Ty::Comp { own, .. } => own.clone(),
            _ => Own::default(),
        },
        Kind::Builtin("direct", v, _) => own_of(&v[0]),
        _ => Own::default(),
    }
}

pub(super) fn with(c: &mut Checker, x: &Call) -> Res<Expr> {
    c.with(x.form, x.pos[0], x.kw.clone())
}

pub(super) fn eval_with(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    e.configure(&x.args[0], x.kw, env)
}

pub(super) fn param(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer_raw(x.pos[0], None)?;
    let k = c.infer(x.pos[1], None)?;
    let read: Vec<&str> = if let Kind::Kw(p) = &k.kind { vec![p] } else { vec![] };
    let e = c.reader(e, x.pos[0], &read, false)?;
    let class = if let Ty::Ref(w) = &e.ty { w.clone() } else { String::new() };
    let own = own_of(&e);
    let e = c.coerce(e, &Ty::Ref("OP".into()), x.pos[0])?;
    if k.ty != Ty::Kw {
        return Err(x.pos[1].error("E210", "a parameter name is written `:Name`"));
    }
    if let Kind::Kw(p) = &k.kind {
        c.parameter_of(x.pos[1], &class, &own, p)?;
    }
    x.done(c, vec![e, k], Ty::Opaque("param".into()))
}

pub(super) fn eval_param(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Param(x.operator(e, 0)?, x.text(e, 1)?))
}

pub(super) fn cross(c: &mut Checker, x: &Call) -> Res<Expr> {
    let top = Ty::Fam("TOP".into());
    let mut v = vec![c.want(x.pos[0], &top)?, c.want(x.pos[1], &top)?];
    let Some(k) = x.kw.first() else { return Err(x.form.error("E211", "`cross` needs `:amount`")) };
    v.push(c.want(k.2, &Ty::sig(Ty::F32))?);
    x.done(c, v, top)
}

pub(super) fn black_like(c: &mut Checker, x: &Call) -> Res<Expr> {
    let top = Ty::Fam("TOP".into());
    let e = c.want(x.pos[0], &top)?;
    x.done(c, vec![e], top)
}

/// `cross` and `black-like`: the backend knows their operators.
pub(super) fn eval_image(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let atoms = x.atoms(e)?;
    let label = e.role(x.name);
    Ok(V::Dyn(e.emit(Rhs::Prim(x.name.into(), atoms), x.form.ty.clone(), vec![], label, &x.form.origin)?))
}

pub(super) fn external(c: &mut Checker, x: &Call) -> Res<Expr> {
    let p = c.want_static(x.pos[0], &Ty::Str, "an external operator name")?;
    let t = c.ty(x.pos[1])?;
    if !matches!(t, Ty::Op(_) | Ty::Fam(_)) {
        return Err(x.pos[1].error("E210", "an external operator has a family or `td/CLASS` type"));
    }
    let mut options = vec![];
    if let Some((_, _, v)) = x.kw.first() {
        if v.kw() != Some("none") {
            return Err(v.error("E211", "`:reads` of an external operator is `:none`; leave it out when its inputs are not known"));
        }
        options.push(("reads".into(), c.expr(x.form, Kind::Kw("none".into()), Ty::Kw)));
    }
    x.with_options(c, vec![p], options, t)
}

pub(super) fn eval_external(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let (at, ty) = (&x.form.origin, &x.form.ty);
    let n = x.text(e, 0)?;
    // The name ends up in paths and generated references, so only operator path characters are accepted.
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/') {
        return e.fail("E104", "an external operator needs a plain name or absolute path", at);
    }
    if e.in_region {
        return e.fail("E451", "native operators are not allowed inside an in-tick loop", at);
    }
    if !x.kw.is_empty() {
        e.independent.insert(n.clone());
    }
    if let Some(b) = e.bindings.iter().find(|b| matches!(&b.rhs, Rhs::External(x) if *x == n)) {
        if b.ty != *ty {
            return e.fail("E210", format!("external `{n}` is used as both {} and {ty}", b.ty), at);
        }
        return Ok(V::Dyn(b.id));
    }
    let label = Label::Exact(format!("external:{}", escape(&n)));
    Ok(V::Dyn(e.emit(Rhs::External(n), ty.clone(), vec!["ReadInput".into()], label, at)?))
}

pub(super) fn none(c: &mut Checker, x: &Call) -> Res<Expr> {
    x.done(c, vec![], Ty::Empty)
}

pub(super) fn eval_none(_: &mut Elab, _: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Empty)
}

fn any_driver() -> Ty {
    Ty::Driver(Box::new(Ty::Opaque("any".into())))
}

pub(super) fn parameter_state(c: &mut Checker, x: &Call) -> Res<Expr> {
    x.done(c, vec![], any_driver())
}

pub(super) fn eval_parameter_state(_: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Driver(if x.name == "keep-observed" { PVal::KeepObserved } else { PVal::ResetToDefault }))
}

pub(super) fn bind(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer(x.pos[0], None)?;
    // A control stands for its parameter.
    let e = if let Ty::Driver(_) = e.ty { e } else { c.coerce(e, &Ty::Opaque("param".into()), x.pos[0])? };
    x.done(c, vec![e], any_driver())
}

pub(super) fn eval_bind(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    match &x.v[0] {
        V::Param(o, p) => Ok(V::Driver(PVal::Bind { target: *o, param: p.clone() })),
        V::Driver(PVal::TdExpr { reads, body: PyAst::Param(_, p) }) if reads.len() == 1 => {
            Ok(V::Driver(PVal::Bind { target: reads[0].1, param: p.clone() }))
        }
        _ => e.fail("E210", "`bind` takes `(param (ref op) :Name)` or a control", &x.form.origin),
    }
}

/// `(opaque :expression "text" :reads {:src (ref op)})` or `(opaque :bind "text")`: a driver as TouchDesigner writes it. `{src}` in the text is
/// the operator that the read names, or the value of the channel.
pub(super) fn opaque(c: &mut Checker, x: &Call) -> Res<Expr> {
    let (reads, text): (Vec<_>, Vec<_>) = x.kw.iter().partition(|o| o.0 == "reads");
    let [(k, _, v)] = text[..] else {
        return Err(x.form.error("E211", "expected `(opaque :expression \"text\")` or `(opaque :bind \"text\")`"));
    };
    let e = c.want_static(v, &Ty::Str, "the text of an opaque value")?;
    let mut options = vec![(k.to_string(), e)];
    if let Some((_, at, r)) = reads.first() {
        if k == "bind" {
            return Err(at.error("E211", "`:reads` belongs to an expression; a bind to an operator is `(bind (param (ref op) :Name))`"));
        }
        let tdc_syntax::syntax::Node::Record(v) = &r.node else {
            return Err(r.error("E103", "`:reads` names its dependencies: `{:src (ref op)}`"));
        };
        for (key, _, op) in v {
            let e = c.infer_raw(op, None)?;
            // A channel stands for its value.
            if matches!(&e.ty, Ty::Channel(_)) || matches!(&e.ty, Ty::Sig(_, d) if d == FRAME) {
                options.push((key.to_string(), e));
                continue;
            }
            let e = c.reader(e, op, &[], false)?;
            options.push((key.to_string(), c.coerce(e, &Ty::Ref("OP".into()), op)?));
        }
    }
    x.with_options(c, vec![], options, any_driver())
}

pub(super) fn eval_opaque(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    let (k, text) = &x.kw[0];
    let v = e.eval(text, env)?;
    let text = e.text(&v, text)?;
    let mut reads = vec![];
    for (key, op) in &x.kw[1..] {
        let v = e.eval(op, env)?;
        let id = match op.ty {
            Ty::Channel(_) | Ty::Sig(..) => match e.atom(&v, op)? {
                Atom::Val(v) => v,
                Atom::Lit(..) => return e.fail("E210", "this value never changes; write it into the text", &op.origin),
            },
            _ => e.op_of(&v, op)?,
        };
        reads.push((key.clone(), id));
    }
    Ok(V::Driver(PVal::Opaque { bind: k == "bind", text, reads }))
}

/// `(export signal)`: TouchDesigner writes the channel into the parameter, without an expression in it.
pub(super) fn export(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.infer(x.pos[0], None)?;
    if !matches!(&e.ty, Ty::Channel(_)) && !matches!(&e.ty, Ty::Sig(_, d) if d == FRAME) {
        let d = Diagnostic::error("E210", "`export` takes a channel").types("a channel or a signal", &e.ty);
        return Err(x.pos[0].locate(d.fix("write `(export (channel op \"name\"))`", None)));
    }
    x.done(c, vec![e], Ty::Driver(Box::new(Ty::Opaque("export".into()))))
}

pub(super) fn eval_export(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    match e.atom(&x.v[0], &x.args[0])? {
        Atom::Val(v) => Ok(V::Driver(PVal::Export(v))),
        Atom::Lit(..) => e.fail("E210", "`export` takes a channel, and this value never changes; give it to the parameter", &x.form.origin),
    }
}

pub(super) fn pulse(c: &mut Checker, x: &Call) -> Res<Expr> {
    x.done(c, vec![], Ty::Pulse)
}

pub(super) fn eval_pulse(_: &mut Elab, _: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Driver(PVal::Pulse))
}

pub(super) fn separate_ports(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want(x.pos[0], &Ty::List(Box::new(any_op())))?;
    x.done(c, vec![e], Ty::Opaque("ports".into()))
}

pub(super) fn eval_separate_ports(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(V::Ports(x.list(0)?.iter().map(|o| e.op_of(o, &x.args[0])).collect::<Res<_>>()?))
}

pub(super) fn op_text(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want(x.pos[0], &any_op())?;
    x.done(c, vec![e], Ty::Str)
}

/// `op-class`, `op-family` and `op-id` of an operator that the program made or names.
pub(super) fn eval_op_text(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let at = &x.form.origin;
    let o = e.resolve(x.operator(e, 0)?, 0).0;
    let b = e.bindings.iter().find(|b| b.id == o).ok_or_else(|| Diagnostic::error("E210", "operator is not known yet").at(&at.span))?;
    let class = match (&b.rhs, &b.ty) {
        (Rhs::Native(n), _) => &n.class,
        (_, Ty::Op(c)) => c,
        _ => return e.fail("E210", "the class of this operator is not known at build time", at),
    };
    match (x.name, &e.labels[&o]) {
        ("op-class", _) => Ok(string(class)),
        ("op-family", _) => Ok(string(e.target.catalog.classes.get(class).map_or("", |c| &c.family))),
        (_, Label::Exact(p)) => Ok(string(&unescape(p.rsplit('/').next().unwrap_or(p).trim_start_matches("external:")))),
        (_, Label::Role { .. }) => e.fail("E223", "this operator has no explicit id", at),
    }
}

pub(super) fn class_family(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want_static(x.pos[0], &Ty::Str, "a class name")?;
    x.done(c, vec![e], Ty::Str)
}

pub(super) fn class_params(c: &mut Checker, x: &Call) -> Res<Expr> {
    let e = c.want_static(x.pos[0], &Ty::Str, "a class name")?;
    let mut row: std::collections::BTreeMap<_, _> = ["name", "type", "page"].map(|k| (k.to_string(), Ty::Str)).into();
    row.insert("menu".into(), Ty::List(Box::new(Ty::Str)));
    x.done(c, vec![e], Ty::List(Box::new(Ty::Rec(row))))
}

fn class_of<'e>(e: &Elab<'e>, x: &Use) -> Res<&'e tdc_schema::schema::Class> {
    let c = x.text(e, 0)?;
    let known = e.target.catalog.classes.get(&c);
    known.map_or_else(|| e.fail("E301", format!("operator class `{c}` is not in the catalog"), &x.form.origin), Ok)
}

pub(super) fn eval_class_family(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    Ok(string(&class_of(e, &x)?.family))
}

pub(super) fn eval_class_params(e: &mut Elab, x: Use, _: &mut Vec<V>) -> Res<V> {
    let rows = class_of(e, &x)?.params.iter().map(|(n, p)| {
        let menu = p.menu.iter().flat_map(|m| &m.values).map(|x| string(x)).collect();
        let fields = [("name", string(n)), ("type", string(&p.ty)), ("page", string(&p.page)), ("menu", V::List(menu))];
        V::Rec(fields.map(|(k, v)| (k.to_string(), v)).into())
    });
    Ok(V::List(rows.collect()))
}
