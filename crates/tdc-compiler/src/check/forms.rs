//! Types of expressions: literals, names, collections and the forms of the language.
use super::{Checker, GlobalKind, split_args};
use std::collections::BTreeMap;
use std::rc::Rc;
use tdc_schema::resolve::Fit;
use tdc_schema::schema::nearest;
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::expand::SPECIAL;
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::types::*;

/// Better advice than a similar name, where a `let` binds the unknown one further down.
fn defined_later(mut d: Box<Diagnostic>, bindings: &[Syn]) -> Box<Diagnostic> {
    let later = |b: &Syn| b.sym().is_some_and(|n| d.message == format!("unknown name `{}`", n.text));
    if d.code == "E201" && bindings.iter().step_by(2).any(later) {
        d.fixes.clear();
        return d.fix("the same `let` binds it further down; a value stands after everything that it uses, and a loop needs `rec`", None);
    }
    d
}

impl Checker<'_> {
    /// Infers a type. The hint only guides literals and empty collections. A component counts as what its body gives.
    pub(crate) fn infer(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let e = self.infer_raw(s, hint)?;
        self.choose(e, s, &|_| Fit::Yes)
    }

    /// Like `infer`, but a component stays recognizable. For forms that only pass a value on.
    pub(crate) fn infer_raw(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let value = hint.filter(|t| matches!(t, Ty::Comp { .. })).map(|t| t.clone().plain());
        let hint = value.as_ref().or(hint);
        let scalar = hint.map(|t| match t {
            Ty::Sig(t, _) => (**t).clone(),
            t => t.clone(),
        });
        match &s.node {
            Node::Bool(b) => Ok(self.expr(s, Kind::Bool(*b), Ty::Bool)),
            Node::Str(v) => Ok(self.expr(s, Kind::Str(v.clone()), Ty::Str)),
            Node::Kw(k) => Ok(self.expr(s, Kind::Kw(k.clone()), Ty::Kw)),
            Node::Int(i) => match scalar {
                Some(Ty::F32) if (*i as f32) as i128 == *i as i128 => Ok(self.expr(s, Kind::F32(*i as f32), Ty::F32)),
                Some(Ty::F64) if (*i as f64) as i128 == *i as i128 => Ok(self.expr(s, Kind::F64(*i as f64), Ty::F64)),
                Some(t @ (Ty::F32 | Ty::F64)) => Err(s.error("E212", format!("integer {i} is not exactly representable as {t}"))),
                _ => Ok(self.expr(s, Kind::Int(*i), Ty::Int)),
            },
            Node::Dec(d, _) if scalar == Some(Ty::F64) => Ok(self.expr(s, Kind::F64(*d), Ty::F64)),
            Node::Dec(d, _) => self.decimal(s, *d),
            Node::Sym(n) => self.name(s, n),
            Node::Record(v) => self.record(s, v, hint),
            Node::Vector(v) => self.sequence(s, v, hint),
            Node::List(v) => self.form(s, v, hint),
        }
    }

    fn decimal(&mut self, s: &Syn, d: f64) -> Res<Expr> {
        let f = d as f32;
        if !f.is_finite() || (f == 0.0 && d != 0.0) {
            return Err(s.error("E212", format!("{d} is out of range for F32")));
        }
        if f.to_string().parse() != Ok(d) {
            let w = Diagnostic::warning("W212", format!("the literal is rounded to {f} for F32"));
            let w = w
                .types(d, f)
                .fix("calculations have single precision; give the number to the parameter itself, or write `(f64 ...)`", None);
            self.warnings.push(*s.locate(w));
        }
        Ok(self.expr(s, Kind::F32(f), Ty::F32))
    }

    fn name(&mut self, s: &Syn, n: &Name) -> Res<Expr> {
        if let Some((i, t)) = self.local(n) {
            if matches!(t, Ty::State(_)) {
                return Err(s.error("E420", format!("read state `{}` with `(prev {})`", n.text, n.text)));
            }
            return Ok(self.expr(s, Kind::Local(i), t));
        }
        let Some(id) = self.global(n) else { return Err(self.unknown(s, n)) };
        let g = self.globals[&id].clone();
        match g.kind {
            GlobalKind::Def => {
                let t = self.def_type(&id, &g.form)?;
                self.note_call(&id, s);
                Ok(self.expr(s, Kind::Global(id), t))
            }
            GlobalKind::Fn => {
                self.note_call(&id, s);
                let (a, r) = self.signature(&id, s)?;
                Ok(self.expr(s, Kind::FnRef(id), Ty::Fn(a, Box::new(r))))
            }
            k => Err(s.error("E210", format!("`{}` is a {k:?}, not a value", n.text))),
        }
    }

    fn record(&mut self, s: &Syn, fields: &[(String, Span, Syn)], hint: Option<&Ty>) -> Res<Expr> {
        let want = if let Some(Ty::Rec(r)) = hint { Some(r) } else { None };
        let mut out = vec![];
        let mut t = BTreeMap::new();
        for (k, _, x) in fields {
            let e = match want.and_then(|r| r.get(k)) {
                // A sibling that is a component suggests a value, it does not demand one.
                Some(w @ Ty::Comp { .. }) => self.infer_raw(x, Some(w))?,
                Some(w) => self.want(x, w)?,
                None => self.infer_raw(x, None)?,
            };
            t.insert(k.clone(), e.ty.clone());
            out.push((k.clone(), e));
        }
        Ok(self.expr(s, Kind::Record(out), Ty::Rec(t)))
    }

    fn sequence(&mut self, s: &Syn, v: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let (item, size) = match hint {
            Some(Ty::List(t)) => (Some((**t).clone()), None),
            Some(Ty::Vec(n, t)) => (Some((**t).clone()), Some(*n)),
            _ => (None, None),
        };
        if let Some(n) = size
            && n as usize != v.len()
        {
            return Err(s.error("E210", format!("expected {n} components, found {}", v.len())));
        }
        let mut out = vec![];
        let mut t: Option<Ty> = None;
        for x in v {
            let e = match &item {
                // The place decides what a reference to a component means.
                Some(w @ Ty::Ref(_)) => self.want(x, w)?,
                _ => self.infer_raw(x, item.as_ref().or(t.as_ref()))?,
            };
            t = Some(match &t {
                None => e.ty.clone(),
                Some(u) => self
                    .join(u, &e.ty)
                    .ok_or_else(|| x.locate(Diagnostic::error("E210", "collection items have different types").types(u, &e.ty)))?,
            });
            out.push(e);
        }
        let Some(t) = t.or(item) else { return Err(s.error("E210", "the item type of an empty collection is unknown here")) };
        let ty = if let Some(n) = size { Ty::Vec(n, Box::new(t)) } else { Ty::List(Box::new(t)) };
        Ok(self.expr(s, Kind::List(out), ty))
    }

    fn unknown(&self, s: &Syn, n: &Name) -> Box<Diagnostic> {
        let mut names: Vec<&str> = self.scope.iter().map(|x| x.0.text.as_str()).collect();
        names.extend(self.globals.keys().filter(|g| g.module == self.module).map(|g| g.name.text.as_str()));
        names.extend(crate::builtins::NAMES.iter().copied());
        names.extend(SPECIAL);
        let d = Diagnostic::error("E201", format!("unknown name `{}`", n.text));
        s.locate(match nearest(&n.text, names.into_iter()) {
            Some(x) => d.fix(format!("did you mean `{x}`?"), Some(x.clone())),
            None => d,
        })
    }

    fn form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let Some(h) = items.first() else { return Err(s.error("E103", "empty form")) };
        let Some(n) = h.sym() else { return Err(h.error("E103", "a call starts with a name")) };
        if let Some((i, t)) = self.local(n) {
            let Ty::Fn(ps, r) = t.clone() else { return Err(h.error("E210", format!("`{}` has type {t} and cannot be called", n.text))) };
            let args = self.call_args(s, &items[1..], &ps, &n.text)?;
            let f = self.expr(h, Kind::Local(i), t);
            return Ok(self.expr(s, Kind::Apply(Box::new(f), args), *r));
        }
        if let Some(id) = self.global(n) {
            self.note_call(&id, h);
            return match self.globals[&id].kind {
                GlobalKind::Fn => {
                    let (ps, r) = self.signature(&id, h)?;
                    let args = self.call_args(s, &items[1..], &ps, &n.text)?;
                    Ok(self.expr(s, Kind::Call(id, args), r))
                }
                k => Err(h.error("E210", format!("`{}` is a {k:?} and cannot be called", n.text))),
            };
        }
        if let Some(c) = n.text.strip_prefix("td/") {
            return self.operator(s, c, &items[1..]);
        }
        match n.text.as_str() {
            // A form has to stand in the list of all words before anything here takes it.
            word if !SPECIAL.contains(&word) => match crate::builtins::find(word) {
                Some(b) => b.check(self, s, &items[1..], hint),
                None => Err(self.unknown(h, n)),
            },
            "let" => self.let_form(s, items, hint),
            "rec" => self.rec_form(s, items, hint),
            "if" => self.if_form(s, items, hint),
            "for" => self.for_form(s, items, hint),
            "outputs" => self.outputs(s, items, hint),
            "get" => self.get(s, items),
            "fn" => Err(s.error("E103", "a function literal may only be passed to map, filter, fold or sort-by")),
            "prev" => {
                let [_, c] = items else { return Err(s.error("E211", "expected `(prev state)`")) };
                let (i, t) = self.cell(c)?;
                Ok(self.expr(s, Kind::Prev(i), t))
            }
            "iterate" => self.iterate(s, items),
            "clone" => {
                let [_, k, e] = items else { return Err(s.error("E211", "expected `(clone key expr)`")) };
                let k = self.want_static(k, &Ty::Str, "a clone key")?;
                let e = self.infer_raw(e, hint)?;
                let t = e.ty.clone();
                Ok(self.expr(s, Kind::Clone(Box::new(k), Box::new(e)), t))
            }
            "component" => self.component(s, hint),
            "asset" => match items {
                [_, Syn { node: Node::Str(p), .. }] => Ok(self.expr(s, Kind::Str(p.clone()), Ty::Resource("file".into()))),
                _ => Err(s.error("E103", "expected `(asset \"relative/path\")`")),
            },
            "td-expr" | "py-expr" => crate::expression::check_driver(self, s, items),
            "state" | "next" => Err(s.error("E103", format!("`{}` is not allowed here", n.text))),
            _ => Err(self.unknown(h, n)),
        }
    }

    fn if_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let [_, c, a, b] = items else { return Err(s.error("E211", "expected `(if condition then else)`")) };
        let c = self.want_static(c, &Ty::Bool, "an `if` condition (use `select` for signals)")?;
        let x = self.infer_raw(a, hint)?;
        let y = self.infer_raw(b, hint.or(Some(&x.ty)))?;
        let t = self
            .join(&x.ty, &y.ty)
            .ok_or_else(|| b.locate(Diagnostic::error("E210", "branches have different types").types(&x.ty, &y.ty)))?;
        let (x, y) = (self.coerce(x, &t, a)?, self.coerce(y, &t, b)?);
        Ok(self.expr(s, Kind::If(Box::new(c), Box::new(x), Box::new(y)), t))
    }

    fn for_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let [_, b, body] = items else { return Err(s.error("E103", "expected `(for [x xs :key k] body)`")) };
        let Some([x, xs, rest @ ..]) = b.vector() else { return Err(b.error("E103", "expected `[x xs :key k]`")) };
        let list = self.static_list(xs, "a loop collection")?;
        let Ty::List(item) = list.ty.clone() else { unreachable!("static_list returns lists") };
        let name = x.sym().ok_or_else(|| x.error("E103", "loop binder must be a symbol"))?.clone();
        let key = match rest {
            [k, key] if k.kw() == Some("key") => key,
            _ => return Err(b.error("E103", "a `for` needs an explicit `:key`")),
        };
        let hint = if let Some(Ty::List(t)) = hint { Some(&**t) } else { None };
        let (key, body) = self.scoped(vec![(name, *item)], |c| {
            let k = c.infer(key, None)?;
            if !matches!(k.ty, Ty::Int | Ty::Str | Ty::Kw) {
                return Err(key.locate(
                    Diagnostic::error(if k.ty.is_static() { "E210" } else { "E221" }, "a key is a static Int, Str or Keyword")
                        .types("Int, Str or Keyword", &k.ty),
                ));
            }
            Ok((k, c.infer_raw(body, hint)?))
        })?;
        let t = Ty::List(Box::new(body.ty.clone()));
        Ok(self.expr(s, Kind::For { xs: Box::new(list), key: Box::new(key), body: Box::new(body) }, t))
    }

    fn outputs(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        if hint != Some(&Ty::Outputs) || !self.in_patch {
            return Err(s.error("E103", "`outputs` is the final form of a `defpatch`"));
        }
        let a = split_args(&items[1..])?;
        if !a.pos.is_empty() || a.kw.is_empty() {
            return Err(s.error("E103", "expected `(outputs :name expr ...)`"));
        }
        let v = a.kw.iter().map(|(k, _, v)| Ok((k.to_string(), self.infer(v, None)?))).collect::<Res<_>>()?;
        Ok(self.expr(s, Kind::Outputs(v), Ty::Outputs))
    }

    fn get(&mut self, s: &Syn, items: &[Syn]) -> Res<Expr> {
        let [_, r, field] = items else { return Err(s.error("E211", "expected `(get record :field)`")) };
        let e = self.infer(r, None)?;
        let (Ty::Rec(f), Some(k)) = (&e.ty, field.kw()) else {
            return Err(r.error("E210", format!("`get` needs a record and a field name, found {}", e.ty)));
        };
        let Some(t) = f.get(k).cloned() else {
            let d = Diagnostic::error("E201", format!("record has no field `:{k}`")).types(&e.ty, k);
            return Err(field.locate(match nearest(k, f.keys().map(String::as_str)) {
                Some(x) => d.fix(format!("did you mean `:{x}`?"), Some(format!(":{x}"))),
                None => d,
            }));
        };
        Ok(self.expr(s, Kind::Get(Box::new(e), k.into()), t))
    }

    /// A collection whose membership is known at build time. Items may be dynamic.
    pub(crate) fn static_list(&mut self, s: &Syn, what: &str) -> Res<Expr> {
        let e = self.infer(s, None)?;
        match &e.ty {
            Ty::List(_) => Ok(e),
            Ty::Vec(_, t) => {
                let t = Ty::List(t.clone());
                Ok(Expr { ty: t, ..e })
            }
            t => Err(s.locate(
                Diagnostic::error(if t.is_static() { "E210" } else { "E221" }, format!("{what} must be a finite static collection"))
                    .types("(List T)", t),
            )),
        }
    }

    fn call_args(&mut self, s: &Syn, args: &[Syn], ps: &[Ty], name: &str) -> Res<Vec<Expr>> {
        if let Some(k) = args.iter().find(|a| a.kw().is_some())
            && args.len() != ps.len()
        {
            return Err(k.error("E211", format!("`{name}` takes positional arguments only")));
        }
        if args.len() != ps.len() {
            return Err(s.locate(
                Diagnostic::error("E211", format!("`{name}` takes {} arguments, found {}", ps.len(), args.len()))
                    .types(ps.len(), args.len()),
            ));
        }
        args.iter().zip(ps).map(|(a, t)| self.want(a, t)).collect()
    }

    /// Function-valued argument: a `defn` name or a `(fn [x] body)` literal.
    pub(crate) fn callback(&mut self, s: &Syn, params: &[Ty], hint: Option<&Ty>) -> Res<Expr> {
        if s.head().is_some_and(|h| h.text == "fn" && self.local(h).is_none()) {
            let Some([_, ps, body]) = s.list() else { return Err(s.error("E103", "expected `(fn [x] body)`")) };
            let ps = self.params(ps, Some(params))?;
            if ps.len() != params.len() {
                return Err(s.error("E211", format!("expected a function of {} arguments", params.len())));
            }
            for ((_, t), w) in ps.iter().zip(params) {
                if !self.fits(w, t) {
                    return Err(s.locate(Diagnostic::error("E210", "function parameter has the wrong type").types(w, t)));
                }
            }
            let at = self.scope.len();
            let body = self.scoped(ps, |c| c.infer_raw(body, hint))?;
            let t = Ty::Fn(params.to_vec(), Box::new(body.ty.clone()));
            return Ok(self.expr(s, Kind::Lambda(at, Rc::new(body)), t));
        }
        let e = self.infer(s, None)?;
        match &e.ty {
            Ty::Fn(ps, _) if ps.len() == params.len() && params.iter().zip(ps).all(|(a, p)| self.fits(a, p)) => Ok(e),
            t => Err(s.locate(
                Diagnostic::error("E210", "expected a function").types(Ty::Fn(params.to_vec(), Box::new(Ty::Opaque("any".into()))), t),
            )),
        }
    }

    fn let_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let bs = items.get(1).and_then(Syn::vector).ok_or_else(|| s.error("E103", "`let` needs a binding vector"))?;
        let depth = self.scope.len();
        let (out, nexts, body) = self.scoped(vec![], |c| {
            let mut out = vec![];
            for b in bs.chunks(2) {
                let n = b[0].sym().ok_or_else(|| b[0].error("E103", "a binder must be a symbol"))?;
                if c.scope[depth..].iter().any(|x| x.0 == *n) {
                    return Err(b[0].error("E202", format!("`{}` is bound twice in one `let`", n.text)));
                }
                let e = c.infer_raw(&b[1], None).map_err(|d| defined_later(d, bs))?;
                c.scope.push((n.clone(), e.ty.clone()));
                out.push((n.text.clone(), e));
            }
            let (nexts, last) = c.nexts(&items[2..], s)?;
            Ok((out, nexts, c.infer_raw(last, hint)?))
        })?;
        let t = body.ty.clone();
        Ok(self.expr(s, Kind::Let(out, nexts, Box::new(body)), t))
    }

    fn rec_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let [_, bs, body] = items else { return Err(s.error("E103", "expected `(rec [[a TOP] expr ...] body)`")) };
        let bs = bs.vector().ok_or_else(|| bs.error("E103", "`rec` needs a binding vector"))?;
        let names = bs.chunks(2).map(|b| {
            let p = self.params(&b[0].with(Node::Vector(vec![b[0].clone()])), None)?;
            if !matches!(p[0].1, Ty::Fam(_) | Ty::Op(_)) {
                return Err(
                    b[0].error("E210", "`rec` binds native outputs; annotate each name with a family or a class, written `td/CLASS`")
                );
            }
            Ok(p[0].clone())
        });
        let names = names.collect::<Res<Vec<_>>>()?;
        if let Some(i) = (1..names.len()).find(|i| names[..*i].iter().any(|n| n.0 == names[*i].0)) {
            return Err(bs[2 * i].error("E202", format!("`{}` is bound twice", names[i].0.text)));
        }
        self.scoped(names.clone(), |c| {
            let mut out = vec![];
            for (b, (n, t)) in bs.chunks(2).zip(&names) {
                out.push((n.text.clone(), c.want(&b[1], t)?));
            }
            let body = c.infer_raw(body, hint)?;
            let t = body.ty.clone();
            Ok(c.expr(s, Kind::Letrec(out, Box::new(body)), t))
        })
    }

    fn iterate(&mut self, s: &Syn, items: &[Syn]) -> Res<Expr> {
        let (Some(bs), Some((body, opts))) = (items.get(1).and_then(Syn::vector), items.get(2..).and_then(|r| r.split_last())) else {
            return Err(s.error("E103", ITERATE));
        };
        let mut init = vec![];
        let mut names = vec![];
        for b in bs.chunks(2) {
            let n = b[0].sym().ok_or_else(|| b[0].error("E103", "a binder must be a symbol"))?;
            let e = self.infer(&b[1], None)?;
            let t = match &e.ty {
                t @ Ty::Sig(..) => t.clone(),
                t if t.numeric() || *t == Ty::Bool => Ty::sig(t.clone()),
                t => return Err(b[1].error("E451", format!("an in-tick loop carries scalar signals, found {t}"))),
            };
            names.push((n.clone(), t.clone()));
            init.push((n.text.clone(), self.coerce(e, &t, &b[1])?));
        }
        let (max, cond) = iterate_options(s, opts)?;
        let types: Vec<Ty> = names.iter().map(|n| n.1.clone()).collect();
        let bodies = body.vector().unwrap_or(std::slice::from_ref(body));
        if bodies.len() != types.len() {
            return Err(body.error("E211", format!("the loop carries {} values, its body yields {}", types.len(), bodies.len())));
        }
        let (cond, next) = self.scoped(names, |c| {
            let cond = cond.map(|x| c.want(x, &Ty::sig(Ty::Bool))).transpose()?;
            Ok((cond.map(Box::new), bodies.iter().zip(&types).map(|(b, t)| c.want(b, t)).collect::<Res<Vec<_>>>()?))
        })?;
        let t = match &types[..] {
            [one] => one.clone(),
            _ => Ty::Rec(init.iter().map(|x| x.0.clone()).zip(types).collect()),
        };
        Ok(self.expr(s, Kind::Iterate { init, max, cond, next }, t))
    }
}

const ITERATE: &str = "expected `(iterate [x init ...] :max N :while cond body)`";

/// The bound and the condition of an `iterate`.
fn iterate_options<'s>(s: &Syn, opts: &'s [Syn]) -> Res<(u32, Option<&'s Syn>)> {
    let (mut max, mut cond) = (None, None);
    for o in opts.chunks(2) {
        match (o[0].kw(), o.get(1)) {
            (Some("max"), Some(v)) => match v.node {
                Node::Int(n) if (1..=4096).contains(&n) => max = Some(n as u32),
                _ => return Err(v.error("E451", "`:max` is a literal between 1 and 4096")),
            },
            (Some("while"), Some(v)) => cond = Some(v),
            _ => return Err(o[0].error("E103", ITERATE)),
        }
    }
    let Some(max) = max else {
        return Err(s.locate(
            Diagnostic::error("E451", "an in-tick loop needs a proven bound")
                .fix("add `:max N`", None)
                .fix("use a static `for`, or carry state between frames with `state`", None),
        ));
    };
    Ok((max, cond))
}
