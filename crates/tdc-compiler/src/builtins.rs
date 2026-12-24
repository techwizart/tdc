//! Typing rules of the built-in functions.
use crate::check::{Checker, is_literal, split_args};
use tdc_schema::resolve::Fit;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::types::*;

pub const NAMES: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "min",
    "max",
    "mod",
    "abs",
    "neg",
    "floor",
    "sqrt",
    "clamp",
    "sin-cycle",
    "cos-cycle",
    "sin-rad",
    "cos-rad",
    "sin-deg",
    "cos-deg",
    "<",
    "<=",
    ">",
    ">=",
    "=",
    "not=",
    "and",
    "or",
    "not",
    "select",
    "lag",
    "resample",
    "f32",
    "f64",
    "int",
    "str",
    "range",
    "map",
    "filter",
    "fold",
    "zip",
    "sort-by",
    "concat",
    "reverse",
    "count",
    "at",
    "seconds",
    "frames",
    "samples",
    "hz",
    "degrees",
    "radians",
    "cycles",
    "to-seconds",
    "to-radians",
    "to-degrees",
    "to-cycles",
    "magnitude",
    "port",
    "ref",
    "param",
    "channel",
    "reduce",
    "cross",
    "black-like",
    "external",
    "none",
    "keep-observed",
    "reset-to-default",
    "bind",
    "pulse",
    "separate-ports",
    "op-class",
    "op-family",
    "op-id",
    "class-family",
    "class-params",
    "vec",
    "assert",
];

const COMPARE: [&str; 6] = ["<", "<=", ">", ">=", "=", "not="];

fn arity(s: &Syn, name: &str, got: usize, lo: usize, hi: usize) -> Res<()> {
    if (lo..=hi).contains(&got) {
        return Ok(());
    }
    let want = if lo == hi {
        lo.to_string()
    } else if hi == usize::MAX {
        format!("at least {lo}")
    } else {
        format!("{lo} to {hi}")
    };
    Err(s.locate(Diagnostic::error("E211", format!("`{name}` takes {want} arguments, found {got}")).types(want, got)))
}

impl Checker<'_> {
    /// Checks a parameter that is read by name. Components may have custom parameters, which the catalog cannot list.
    pub(crate) fn parameter_of(&mut self, s: &Syn, class: &str, name: &str) -> Res<()> {
        if !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(s.error("E302", format!("`{name}` is not a parameter name")));
        }
        match self.target.catalog.classes.get(class) {
            Some(k) if k.params.contains_key(name) => {}
            Some(k) if k.family != "COMP" => {
                let d = Diagnostic::error("E302", format!("{class} has no parameter `{name}`"));
                return Err(s.locate(match tdc_schema::schema::nearest(name, k.params.keys().map(String::as_str)) {
                    Some(n) => d.fix(format!("did you mean `:{n}`?"), Some(format!(":{n}"))),
                    None => d,
                }));
            }
            _ => self.warnings.push(*s.locate(Diagnostic::warning("W312", format!("parameter `{name}` is not described by the catalog")))),
        }
        Ok(())
    }

    /// Decides between a component and the operator that it gives by the parameters that are read. `data` is a read of channels or sizes,
    /// which a component does not have. Custom parameters are in no catalog, so every component may have one that the catalog lacks.
    pub(crate) fn reader(&mut self, e: Expr, s: &Syn, params: &[&str], data: bool) -> Res<Expr> {
        let Ty::Comp { value, .. } = &e.ty else { return Ok(e) };
        let Ty::Ref(inner) = (**value).clone() else { return self.choose(e, s, &|_| Fit::Yes) };
        let classes = &self.target.catalog.classes;
        let fit = |c: &str| match classes.get(c) {
            _ if data => {
                if c == inner {
                    Fit::Yes
                } else {
                    Fit::No
                }
            }
            Some(k) if !params.iter().all(|p| k.params.contains_key(p)) => {
                if k.family == "COMP" {
                    Fit::Open
                } else {
                    Fit::No
                }
            }
            _ => Fit::Yes,
        };
        self.choose(e, s, &fit)
    }

    /// Types a homogeneous numeric operation: one scalar type, one time domain.
    fn numeric(&mut self, args: &[&Syn], hint: Option<&Ty>) -> Res<(Vec<Expr>, Ty, Option<String>)> {
        let mut out: Vec<Option<Expr>> = args.iter().map(|_| None).collect();
        let mut base: Option<Ty> = None;
        let mut domain: Option<String> = None;
        for (i, a) in args.iter().enumerate().filter(|(_, a)| !is_literal(a)) {
            let e = self.infer(a, hint)?;
            let t = match &e.ty {
                Ty::Sig(t, d) => {
                    if domain.as_ref().is_some_and(|x| x != d) {
                        return Err(a.locate(
                            Diagnostic::error("E210", "signals of different time domains need an explicit `resample`")
                                .types(domain.expect("checked"), d),
                        ));
                    }
                    domain = Some(d.clone());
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
                return Err(a.locate(
                    Diagnostic::error("E210", format!("operands have different types {b} and {t}; convert explicitly")).types(b, &t),
                ));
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
            let e = self.infer(a, Some(&base))?;
            if e.ty != base {
                return Err(a.locate(Diagnostic::error("E210", format!("expected {base}, found {}", e.ty)).types(&base, &e.ty)));
            }
            out[i] = Some(e);
        }
        Ok((out.into_iter().map(|e| e.expect("every operand typed")).collect(), base, domain))
    }
}

pub(crate) fn check(c: &mut Checker, s: &Syn, name: &'static str, args: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
    let a = split_args(args)?;
    let n = a.pos.len();
    let many = usize::MAX;
    let allowed: &[&str] = match name {
        "lag" => &["key", "attack", "release"],
        "resample" => &["to", "policy"],
        "to-seconds" => &["rate"],
        "reduce" => &["policy"],
        "cross" => &["amount"],
        "external" => &["reads"],
        _ => &[],
    };
    if let Some(k) = a.kw.iter().find(|k| !allowed.contains(&k.0)) {
        let d = Diagnostic::error("E211", format!("`{name}` has no keyword argument `:{}`", k.0));
        return Err(k.1.locate(match tdc_schema::schema::nearest(k.0, allowed.iter().copied()) {
            Some(x) => d.fix(format!("did you mean `:{x}`?"), Some(format!(":{x}"))),
            None => d,
        }));
    }
    let wrap = |t: Ty, d: Option<String>| if let Some(d) = d { Ty::Sig(Box::new(t), d) } else { t };
    let done = |c: &Checker, args: Vec<Expr>, t: Ty| Ok(c.expr(s, Kind::Builtin(name, args, vec![]), t));
    let any_op = Ty::Fam("OP".into());
    match name {
        "+" | "-" | "*" | "/" | "min" | "max" | "mod" => {
            arity(s, name, n, if name == "-" { 1 } else { 2 }, if matches!(name, "/" | "mod") { 2 } else { many })?;
            // A quantity may be scaled by a plain number.
            if matches!(name, "*" | "/") && n == 2 && !is_literal(a.pos[0]) {
                let q = c.infer(a.pos[0], None)?;
                if let Ty::Unit(_) = q.ty {
                    let k = c.want(a.pos[1], &Ty::F32)?;
                    let t = q.ty.clone();
                    return done(c, vec![q, k], t);
                }
            }
            let (v, t, d) = c.numeric(&a.pos, hint)?;
            if matches!(t, Ty::Unit(_)) && matches!(name, "*" | "/" | "mod") {
                return Err(s.error("E210", format!("`{name}` is not defined between two quantities")));
            }
            if matches!(name, "/" | "mod") && matches!(v[1].kind, Kind::Int(0) | Kind::F32(0.0) | Kind::F64(0.0)) {
                return Err(a.pos[1].error("E212", "division by a static zero"));
            }
            done(c, v, wrap(t, d))
        }
        "abs" | "neg" | "floor" | "sqrt" | "clamp" | "sin-cycle" | "cos-cycle" | "sin-rad" | "cos-rad" | "sin-deg" | "cos-deg" => {
            let k = if name == "clamp" { 3 } else { 1 };
            arity(s, name, n, k, k)?;
            // Trigonometric functions name their unit; a quantity of that unit is also accepted.
            let unit = match &name[name.len().min(4)..] {
                _ if !name.starts_with("sin-") && !name.starts_with("cos-") => None,
                "cycle" => Some(Dim::Cycles),
                "rad" => Some(Dim::Radians),
                _ => Some(Dim::Degrees),
            };
            if let Some(u) = unit
                && !is_literal(a.pos[0])
            {
                let e = c.infer(a.pos[0], Some(&Ty::F32))?;
                if let Ty::Unit(d) = e.ty {
                    if d != u {
                        return Err(a.pos[0]
                            .locate(Diagnostic::error("E210", format!("`{name}` takes {}", u.name())).types(Ty::Unit(u), Ty::Unit(d))));
                    }
                    return done(c, vec![e], Ty::F32);
                }
            }
            let (v, t, d) = c.numeric(&a.pos, hint)?;
            if (unit.is_some() || name == "sqrt" || name == "floor") && !matches!(t, Ty::F32 | Ty::F64) {
                return Err(a.pos[0].locate(Diagnostic::error("E210", format!("`{name}` needs a floating-point value")).types("F32", &t)));
            }
            done(c, v, wrap(t, d))
        }
        _ if COMPARE.contains(&name) => {
            arity(s, name, n, 2, 2)?;
            if name == "=" || name == "not=" {
                let x = c.infer(a.pos[0], None)?;
                if matches!(x.ty, Ty::Str | Ty::Kw | Ty::Bool) {
                    let t = x.ty.clone();
                    let y = c.want(a.pos[1], &t)?;
                    return done(c, vec![x, y], Ty::Bool);
                }
            }
            let (v, _, d) = c.numeric(&a.pos, None)?;
            done(c, v, wrap(Ty::Bool, d))
        }
        "and" | "or" | "not" => {
            arity(s, name, n, if name == "not" { 1 } else { 2 }, if name == "not" { 1 } else { many })?;
            let mut v = vec![];
            let mut d = None;
            for x in &a.pos {
                let e = c.infer(x, None)?;
                match &e.ty {
                    Ty::Bool => {}
                    Ty::Sig(t, dom) if **t == Ty::Bool && d.as_ref().is_none_or(|o| o == dom) => d = Some(dom.clone()),
                    t => return Err(x.locate(Diagnostic::error("E210", format!("expected Bool, found {t}")).types("Bool", t))),
                }
                v.push(e);
            }
            done(c, v, wrap(Ty::Bool, d))
        }
        "select" => {
            arity(s, name, n, 3, 3)?;
            let m = c.want(a.pos[0], &Ty::sig(Ty::Bool))?;
            let (mut v, t, d) = c.numeric(&a.pos[1..], hint)?;
            if d.as_deref().is_some_and(|d| d != FRAME) {
                return Err(s.error("E210", "`select` works in the frame domain"));
            }
            v.insert(0, m);
            done(c, v, Ty::sig(t))
        }
        "lag" => {
            arity(s, name, n, 1, 1)?;
            let x = c.want(a.pos[0], &Ty::sig(Ty::F32))?;
            let mut kw = vec![];
            for (k, _, v) in &a.kw {
                let t = if *k == "key" { Ty::Str } else { Ty::Unit(Dim::Seconds) };
                kw.push((k.to_string(), c.want_static(v, &t, "a lag setting")?));
            }
            for k in ["attack", "release"] {
                if !kw.iter().any(|x| x.0 == k) {
                    return Err(s.error("E211", format!("`lag` needs `:{k}`")));
                }
            }
            Ok(c.expr(s, Kind::Builtin(name, vec![x], kw), Ty::sig(Ty::F32)))
        }
        "resample" => {
            arity(s, name, n, 1, 1)?;
            let x = c.infer(a.pos[0], None)?;
            let Ty::Sig(t, _) = &x.ty else { return Err(a.pos[0].error("E210", format!("`resample` takes a signal, found {}", x.ty))) };
            let word = |k: &str| a.kw.iter().find(|x| x.0 == k).and_then(|x| x.2.kw()).map(str::to_string);
            let (Some(to), Some(policy)) = (word("to"), word("policy")) else {
                return Err(s.error("E210", "changing the time domain needs `:to :domain` and an explicit `:policy`"));
            };
            if !["hold", "mean", "last"].contains(&policy.as_str()) {
                return Err(s.error("E210", format!("unknown resampling policy `:{policy}`; use :hold, :mean or :last")));
            }
            let ty = Ty::Sig(t.clone(), to);
            let p = c.expr(s, Kind::Kw(policy), Ty::Kw);
            Ok(c.expr(s, Kind::Builtin(name, vec![x], vec![("policy".into(), p)]), ty))
        }
        "f32" | "f64" | "int" => {
            arity(s, name, n, 1, 1)?;
            let to = match name {
                "f32" => Ty::F32,
                "f64" => Ty::F64,
                _ => Ty::Int,
            };
            let (v, _, d) = c.numeric(&a.pos, None)?;
            done(c, v, wrap(to, d))
        }
        "str" => {
            let v = a.pos.iter().map(|x| {
                let e = c.infer(x, None)?;
                match e.ty {
                    Ty::Str | Ty::Int | Ty::Kw | Ty::F32 | Ty::F64 | Ty::Bool => Ok(e),
                    ref t => Err(x.locate(
                        Diagnostic::error(if t.is_static() { "E210" } else { "E221" }, format!("`str` joins static values, found {t}"))
                            .types("static scalar", t),
                    )),
                }
            });
            let v = v.collect::<Res<_>>()?;
            done(c, v, Ty::Str)
        }
        "range" => {
            arity(s, name, n, 1, 2)?;
            let v = a.pos.iter().map(|x| c.want_static(x, &Ty::Int, "a range bound")).collect::<Res<_>>()?;
            done(c, v, Ty::List(Box::new(Ty::Int)))
        }
        "map" | "filter" | "sort-by" => {
            arity(s, name, n, 2, 2)?;
            let xs = c.static_list(a.pos[1], "a collection")?;
            let Ty::List(item) = xs.ty.clone() else { unreachable!("static_list returns lists") };
            let want = match (name, hint) {
                ("filter", _) => Some(Ty::Bool),
                ("map", Some(Ty::List(t))) => Some((**t).clone()),
                _ => None,
            };
            let f = c.callback(a.pos[0], &[(*item).clone()], want.as_ref())?;
            let Ty::Fn(_, r) = f.ty.clone() else { unreachable!("callback returns functions") };
            let r = if name == "map" { r } else { Box::new(r.plain()) };
            let t = match name {
                "map" => Ty::List(r),
                "filter" if *r == Ty::Bool => Ty::List(item),
                "filter" => {
                    return Err(a.pos[0].locate(
                        Diagnostic::error(if r.is_static() { "E210" } else { "E221" }, "a filter condition is a static Bool")
                            .types("Bool", r),
                    ));
                }
                _ if matches!(*r, Ty::Int | Ty::F32 | Ty::F64 | Ty::Str) => Ty::List(item),
                _ => {
                    return Err(a.pos[0].locate(
                        Diagnostic::error(if r.is_static() { "E210" } else { "E221" }, "a sort key is a static number or Str")
                            .types("number or Str", r),
                    ));
                }
            };
            done(c, vec![f, xs], t)
        }
        "fold" => {
            arity(s, name, n, 3, 3)?;
            let xs = c.static_list(a.pos[2], "a collection")?;
            let Ty::List(item) = xs.ty.clone() else { unreachable!("static_list returns lists") };
            let init = c.infer(a.pos[1], hint)?;
            let mut acc = init.ty.clone();
            let mut f = c.callback(a.pos[0], &[acc.clone(), (*item).clone()], Some(&acc))?;
            let result = |f: &Expr| if let Ty::Fn(_, r) = &f.ty { r.clone().plain() } else { unreachable!("callback returns functions") };
            if !c.fits(&result(&f), &acc) {
                // A static seed may become a signal in the first step.
                acc = c.join(&acc, &result(&f)).ok_or_else(|| {
                    a.pos[0].locate(Diagnostic::error("E210", "the fold step changes the accumulator type").types(&acc, result(&f)))
                })?;
                f = c.callback(a.pos[0], &[acc.clone(), (*item).clone()], Some(&acc))?;
                if !c.fits(&result(&f), &acc) {
                    return Err(
                        a.pos[0].locate(Diagnostic::error("E210", "the fold step changes the accumulator type").types(&acc, result(&f)))
                    );
                }
            }
            done(c, vec![f, init, xs], acc)
        }
        "zip" => {
            arity(s, name, n, 2, 2)?;
            let (x, y) = (c.static_list(a.pos[0], "a collection")?, c.static_list(a.pos[1], "a collection")?);
            let (Ty::List(p), Ty::List(q)) = (x.ty.clone(), y.ty.clone()) else { unreachable!("static_list returns lists") };
            done(c, vec![x, y], Ty::List(Box::new(Ty::Rec([("first".to_string(), *p), ("second".to_string(), *q)].into()))))
        }
        "concat" => {
            arity(s, name, n, 1, many)?;
            let mut t: Option<Ty> = None;
            let mut v = vec![];
            for x in &a.pos {
                let e = c.infer(x, hint.or(t.as_ref()))?;
                if !matches!(e.ty, Ty::List(_)) {
                    return Err(x.locate(Diagnostic::error("E210", "`concat` joins lists").types("(List T)", &e.ty)));
                }
                let Ty::List(i) = &e.ty else { unreachable!("checked") };
                t = Some(match &t {
                    Some(Ty::List(u)) => Ty::List(Box::new(
                        c.join(u, i).ok_or_else(|| x.locate(Diagnostic::error("E210", "lists hold different types").types(u, i)))?,
                    )),
                    _ => e.ty.clone(),
                });
                v.push(e);
            }
            done(c, v, t.expect("at least one list"))
        }
        "reverse" | "count" => {
            arity(s, name, n, 1, 1)?;
            let e = c.static_list(a.pos[0], "a collection")?;
            let t = if name == "count" { Ty::Int } else { e.ty.clone() };
            done(c, vec![e], t)
        }
        "at" => {
            arity(s, name, n, 2, 2)?;
            let e = c.static_list(a.pos[0], "a collection")?;
            let i = c.want_static(a.pos[1], &Ty::Int, "an index")?;
            let Ty::List(t) = e.ty.clone() else { unreachable!("static_list returns lists") };
            done(c, vec![e, i], *t)
        }
        "vec" => {
            arity(s, name, n, 1, many)?;
            let mut e = c.infer(&s.with(Node::Vector(args.to_vec())), None)?;
            if let Ty::List(t) = e.ty {
                e.ty = Ty::Vec(n as u32, t);
            }
            Ok(e)
        }
        "seconds" | "frames" | "samples" | "hz" | "degrees" | "radians" | "cycles" => {
            arity(s, name, n, 1, 1)?;
            let d = Dim::ALL.iter().find(|d| d.0 == name).expect("listed").1;
            let e = c.want_static(a.pos[0], &Ty::F32, "a quantity")?;
            done(c, vec![e], Ty::Unit(d))
        }
        "to-seconds" | "to-radians" | "to-degrees" | "to-cycles" | "magnitude" => {
            arity(s, name, n, 1, 1)?;
            let e = c.infer(a.pos[0], None)?;
            let Ty::Unit(d) = e.ty else {
                return Err(a.pos[0].locate(Diagnostic::error("E210", format!("`{name}` converts a quantity")).types("quantity", &e.ty)));
            };
            let mut kw = vec![];
            let (ok, to) = match name {
                "magnitude" => (true, Ty::F32),
                "to-seconds" => {
                    if let Some((_, _, r)) = a.kw.first() {
                        kw.push(("rate".to_string(), c.want_static(r, &Ty::Unit(Dim::Hz), "a rate")?));
                    }
                    if matches!(d, Dim::Frames | Dim::Samples) && kw.is_empty() {
                        return Err(s.error("E210", format!("converting {} to seconds needs `:rate (hz ...)`", d.name())));
                    }
                    (matches!(d, Dim::Seconds | Dim::Frames | Dim::Samples), Ty::Unit(Dim::Seconds))
                }
                "to-radians" => (matches!(d, Dim::Degrees | Dim::Radians | Dim::Cycles), Ty::Unit(Dim::Radians)),
                "to-degrees" => (matches!(d, Dim::Degrees | Dim::Radians | Dim::Cycles), Ty::Unit(Dim::Degrees)),
                _ => (matches!(d, Dim::Degrees | Dim::Radians | Dim::Cycles), Ty::Unit(Dim::Cycles)),
            };
            if !ok {
                return Err(a.pos[0]
                    .locate(Diagnostic::error("E210", format!("{} cannot be converted by `{name}`", d.name())).types(&to, Ty::Unit(d))));
            }
            Ok(c.expr(s, Kind::Builtin(name, vec![e], kw), to))
        }
        "port" => {
            arity(s, name, n, 2, 2)?;
            let o = c.infer(a.pos[0], None)?;
            let Ty::Op(class) = &o.ty else {
                return Err(
                    a.pos[0].locate(Diagnostic::error("E210", "`port` selects an output of a concrete operator").types("td/CLASS", &o.ty))
                );
            };
            let i = c.want_static(a.pos[1], &Ty::Int, "an output index")?;
            // The connectors of a component from a file can only be wired; code cannot read them.
            let f = if c.target.tox(class).is_some() { "OP".into() } else { c.target.catalog.classes[class].family.clone() };
            done(c, vec![o, i], Ty::Fam(f))
        }
        "ref" => {
            arity(s, name, n, 1, 1)?;
            let e = c.infer_raw(a.pos[0], None)?;
            let t = match &e.ty {
                Ty::Op(x) | Ty::Fam(x) => Ty::Ref(x.clone()),
                Ty::Comp { class, named, value } => match &**value {
                    // Both stay possible until the place that uses it is known.
                    Ty::Op(x) | Ty::Fam(x) => Ty::Comp { class: class.clone(), named: *named, value: Box::new(Ty::Ref(x.clone())) },
                    Ty::Ref(_) => return Ok(e),
                    _ => return Ok(c.component_of(e, s)),
                },
                Ty::Ref(_) => return Ok(e),
                t => return Err(a.pos[0].locate(Diagnostic::error("E210", "`ref` takes an operator").types("operator", t))),
            };
            done(c, vec![e], t)
        }
        "param" => {
            arity(s, name, n, 2, 2)?;
            let e = c.infer_raw(a.pos[0], None)?;
            let k = c.infer(a.pos[1], None)?;
            let read: Vec<&str> = if let Kind::Kw(p) = &k.kind { vec![p] } else { vec![] };
            let e = c.reader(e, a.pos[0], &read, false)?;
            let class = if let Ty::Ref(w) = &e.ty { w.clone() } else { String::new() };
            let e = c.coerce(e, &Ty::Ref("OP".into()), a.pos[0])?;
            if k.ty != Ty::Kw {
                return Err(a.pos[1].error("E210", "a parameter name is written `:Name`"));
            }
            if let Kind::Kw(p) = &k.kind {
                c.parameter_of(a.pos[1], &class, p)?;
            }
            done(c, vec![e, k], Ty::Opaque("param".into()))
        }
        "channel" => {
            arity(s, name, n, 2, 2)?;
            let e = c.want(a.pos[0], &Ty::Fam("CHOP".into()))?;
            let k = c.infer(a.pos[1], None)?;
            if !matches!(k.ty, Ty::Int | Ty::Str) {
                return Err(a.pos[1].locate(Diagnostic::error("E210", "a channel is selected by name or index").types("Str or Int", &k.ty)));
            }
            done(c, vec![e, k], Ty::Channel(Box::new(Ty::F32)))
        }
        "reduce" => {
            arity(s, name, n, 1, 1)?;
            let e = c.infer(a.pos[0], None)?;
            let Ty::Stream(t) = &e.ty else {
                return Err(a.pos[0].locate(Diagnostic::error("E210", "`reduce` aggregates a stream").types("(Stream T)", &e.ty)));
            };
            let Some(p) = a.kw.first().and_then(|k| k.2.kw()).filter(|p| ["mean", "last", "max", "rms"].contains(p)) else {
                return Err(s.error("E210", "a stream needs an explicit `:policy` (:mean, :last, :max or :rms)"));
            };
            let t = Ty::Sig(t.clone(), FRAME.into());
            let p = c.expr(s, Kind::Kw(p.into()), Ty::Kw);
            Ok(c.expr(s, Kind::Builtin(name, vec![e], vec![("policy".into(), p)]), t))
        }
        "cross" => {
            arity(s, name, n, 2, 2)?;
            let top = Ty::Fam("TOP".into());
            let mut v = vec![c.want(a.pos[0], &top)?, c.want(a.pos[1], &top)?];
            let Some(k) = a.kw.first() else { return Err(s.error("E211", "`cross` needs `:amount`")) };
            v.push(c.want(k.2, &Ty::sig(Ty::F32))?);
            done(c, v, top)
        }
        "black-like" => {
            arity(s, name, n, 1, 1)?;
            let top = Ty::Fam("TOP".into());
            let e = c.want(a.pos[0], &top)?;
            done(c, vec![e], top)
        }
        "external" => {
            arity(s, name, n, 2, 2)?;
            let p = c.want_static(a.pos[0], &Ty::Str, "an external operator name")?;
            let t = c.ty(a.pos[1])?;
            if !matches!(t, Ty::Op(_) | Ty::Fam(_)) {
                return Err(a.pos[1].error("E210", "an external operator has a family or `td/CLASS` type"));
            }
            let mut options = vec![];
            if let Some(k) = a.kw.first() {
                if k.2.kw() != Some("none") {
                    return Err(k
                        .2
                        .error("E211", "`:reads` of an external operator is `:none`; leave it out when its inputs are not known"));
                }
                options.push(("reads".into(), c.expr(s, Kind::Kw("none".into()), Ty::Kw)));
            }
            Ok(c.expr(s, Kind::Builtin(name, vec![p], options), t))
        }
        "none" => {
            arity(s, name, n, 0, 0)?;
            done(c, vec![], Ty::Empty)
        }
        "keep-observed" | "reset-to-default" => {
            arity(s, name, n, 0, 0)?;
            done(c, vec![], Ty::Driver(Box::new(Ty::Opaque("any".into()))))
        }
        "bind" => {
            arity(s, name, n, 1, 1)?;
            let e = c.want(a.pos[0], &Ty::Opaque("param".into()))?;
            done(c, vec![e], Ty::Driver(Box::new(Ty::Opaque("any".into()))))
        }
        "pulse" => {
            arity(s, name, n, 0, 0)?;
            done(c, vec![], Ty::Pulse)
        }
        "separate-ports" => {
            arity(s, name, n, 1, 1)?;
            let e = c.want(a.pos[0], &Ty::List(Box::new(any_op)))?;
            done(c, vec![e], Ty::Opaque("ports".into()))
        }
        "op-class" | "op-family" | "op-id" => {
            arity(s, name, n, 1, 1)?;
            let e = c.want(a.pos[0], &any_op)?;
            done(c, vec![e], Ty::Str)
        }
        "class-family" | "class-params" => {
            arity(s, name, n, 1, 1)?;
            let e = c.want_static(a.pos[0], &Ty::Str, "a class name")?;
            let row = Ty::Rec(
                ["name", "type", "page"]
                    .iter()
                    .map(|k| (k.to_string(), Ty::Str))
                    .chain([("menu".into(), Ty::List(Box::new(Ty::Str)))])
                    .collect(),
            );
            done(c, vec![e], if name == "class-family" { Ty::Str } else { Ty::List(Box::new(row)) })
        }
        "assert" => {
            arity(s, name, n, 3, 3)?;
            let p = c.want_static(a.pos[0], &Ty::Bool, "an assertion")?;
            let m = c.want_static(a.pos[1], &Ty::Str, "an assertion message")?;
            let e = c.infer_raw(a.pos[2], hint)?;
            let t = e.ty.clone();
            done(c, vec![p, m, e], t)
        }
        other => Err(s.error("E201", format!("built-in `{other}` has no typing rule"))),
    }
}
