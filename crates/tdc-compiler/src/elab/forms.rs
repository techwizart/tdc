//! Evaluation of the forms of the language.
use super::{Closure, Elab, Label, Scope, V};
use crate::builtins;
use std::collections::BTreeSet;
use std::rc::Rc;
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

impl Elab<'_> {
    pub(super) fn eval_kind(&mut self, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        Ok(match &e.kind {
            Kind::Bool(b) => V::Lit(Lit::Bool(*b)),
            Kind::Int(i) => V::Lit(Lit::Int(*i)),
            Kind::F32(f) => V::Lit(Lit::F32(*f)),
            Kind::F64(f) => V::Lit(Lit::F64(*f)),
            Kind::Str(s) => V::Lit(Lit::Str(s.clone())),
            Kind::Kw(k) => V::Kw(k.clone()),
            Kind::Local(i) => env[*i].clone(),
            Kind::Global(id) => self.global(id)?,
            Kind::FnRef(id) => V::Fn(Rc::new(Closure::Global(id.clone()))),
            Kind::Lambda(_, body) => V::Fn(Rc::new(Closure::Lambda { env: env.clone(), body: body.clone() })),
            Kind::Let(bs, nexts, body) => {
                self.bind(bs, env)?;
                self.writes(nexts, env)?;
                self.eval(body, env)?
            }
            Kind::Letrec(bs, body) => {
                self.bind_mutually(bs, e, env)?;
                self.eval(body, env)?
            }
            Kind::Call(id, args) => {
                let v = self.raw_args(args, env)?;
                self.call(id, v, at)?
            }
            Kind::Apply(f, args) => {
                let f = self.eval(f, env)?.plain();
                let v = self.raw_args(args, env)?;
                self.apply(&f, v, at)?
            }
            Kind::If(c, a, b) => match self.arg(0, c, env)? {
                V::Lit(Lit::Bool(true)) => self.eval(a, env)?,
                V::Lit(Lit::Bool(false)) => self.eval(b, env)?,
                _ => return self.fail("E221", "an `if` condition must be static", at),
            },
            Kind::For { xs, key, body } => self.keyed_loop(xs, key, body, e, env)?,
            Kind::Record(v) => V::Rec(v.iter().map(|(k, x)| Ok((k.clone(), self.at(k.clone(), |s| s.eval(x, env))?))).collect::<Res<_>>()?),
            Kind::List(v) => V::List(self.raw_args(v, env)?),
            Kind::Get(r, k) => match self.arg(0, r, env)? {
                V::Rec(m) => {
                    m.get(k).cloned().ok_or_else(|| Diagnostic::error("E201", format!("record has no field `:{k}`")).at(&at.span))?
                }
                _ => return self.fail("E210", "expected a record", at),
            },
            Kind::Prev(i) => self.prev(*i, e, env)?,
            Kind::Outputs(v) => V::Outputs(
                v.iter()
                    .map(|(k, x)| {
                        let scope = Scope { prefix: self.scope.prefix.clone(), binder: Some(k.clone()) };
                        Ok((k.clone(), self.within(scope, |s| s.eval(x, env))?))
                    })
                    .collect::<Res<_>>()?,
            ),
            Kind::Clone(k, x) => {
                let k = self.arg(0, k, env)?;
                let k = self.text(&k, x)?;
                let scope = Scope { prefix: format!("{}/{}", self.base(), escape(&k)), binder: None };
                let held = std::mem::replace(&mut self.clone, scope.prefix.clone());
                let r = self.within(scope, |s| s.eval(x, env));
                self.clone = held;
                r?
            }
            Kind::Component(c) => self.component(c, e, env)?,
            Kind::TdExpr { reads, body } => self.td_expr(reads, body, env)?,
            Kind::PyExpr { asset, reads, reason } => self.py_expr(asset, reads, reason, env)?,
            Kind::Op(class, a) => self.operator(class, a, e, env)?,
            Kind::Foreign(id, inputs, key, uniforms) => self.foreign(id, inputs, key.as_deref(), uniforms, e, env)?,
            Kind::Iterate { init, max, cond, next } => self.region(init, *max, cond.as_deref(), next, e, env)?,
            Kind::Builtin("component", args, _) => builtins::component(self, &args[0], e, env)?,
            Kind::Builtin(name, args, kw) => match builtins::find(name) {
                Some(b) => b.eval(self, args, kw, e, env)?,
                None => return self.fail("E201", format!("built-in `{name}` is not implemented"), at),
            },
        })
    }

    fn raw_args(&mut self, args: &[Expr], env: &mut Vec<V>) -> Res<Vec<V>> {
        args.iter().enumerate().map(|(i, a)| self.raw_arg(i, a, env)).collect()
    }

    /// A `def` is evaluated once, when it is first used.
    fn global(&mut self, id: &Gid) -> Res<V> {
        if let Some(v) = self.globals.get(id) {
            return Ok(v.clone());
        }
        let d = &self.unit.defs[id];
        let v = self.within(Scope { prefix: id.to_string(), binder: None }, |s| s.eval(d, &mut vec![]))?;
        self.globals.insert(id.clone(), v.clone());
        Ok(v)
    }

    fn bind(&mut self, bs: &[(String, Expr)], env: &mut Vec<V>) -> Res<()> {
        // Without a binder this is the prefix of the scope.
        let prefix = self.base();
        for (n, x) in bs {
            let v = self.within(Scope { prefix: prefix.clone(), binder: Some(n.clone()) }, |s| s.eval(x, env))?;
            env.push(v);
        }
        Ok(())
    }

    /// Bindings of `rec`: every name stands for a forward value first, which is then tied to its definition.
    fn bind_mutually(&mut self, bs: &[(String, Expr)], e: &Expr, env: &mut Vec<V>) -> Res<()> {
        let mut ids = vec![];
        for (n, x) in bs {
            let id = self.next_id;
            self.next_id += 1;
            self.labels.insert(id, Label::Exact(format!("{}/{n}", self.base())));
            self.bindings.push(Binding {
                id,
                path: String::new(),
                ty: x.ty.clone(),
                effects: vec![],
                rhs: Rhs::Forward,
                origin: e.origin.clone(),
                calls: vec![],
            });
            ids.push(id);
            env.push(V::Dyn(id));
        }
        for ((n, x), id) in bs.iter().zip(ids) {
            let scope = Scope { prefix: self.scope.prefix.clone(), binder: Some(n.clone()) };
            let v = self.within(scope, |s| s.eval(x, env))?;
            // Following the names defined so far must not lead back to this one.
            match v.plain() {
                v @ (V::Dyn(t) | V::Port(t, _)) if self.resolve(t, 0).0 != id => self.forwards.insert(id, v),
                _ => return self.fail("E410", format!("`{n}` is defined only in terms of itself"), &x.origin),
            };
        }
        Ok(())
    }

    fn keyed_loop(&mut self, xs: &Expr, key: &Expr, body: &Expr, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let V::List(items) = self.arg(0, xs, env)? else { return self.fail("E221", "a loop needs a static collection", &e.origin) };
        let base = if self.scope.binder.is_some() { self.base() } else { format!("{}/for", self.scope.prefix) };
        let mut seen = BTreeSet::new();
        let mut out = vec![];
        for x in items {
            env.push(x);
            let k = match self.eval(key, env)?.plain() {
                V::Lit(Lit::Int(i)) => format!("i:{i}"),
                V::Lit(Lit::Str(s)) => format!("s:{}", escape(&s)),
                V::Kw(s) => format!("k:{}", escape(&s)),
                _ => return self.fail("E221", "a loop key must be static", &key.origin),
            };
            if !seen.insert(k.clone()) {
                return self.fail("E202", format!("loop key `{k}` is used twice"), &key.origin);
            }
            // The operand position continues into the loop, like into a call.
            let old = std::mem::replace(&mut self.scope, Scope { prefix: format!("{base}/{k}"), binder: None });
            let v = self.eval(body, env);
            self.scope = old;
            out.push(v?);
            env.pop();
        }
        Ok(V::List(out))
    }

    fn prev(&mut self, cell: usize, e: &Expr, env: &[V]) -> Res<V> {
        let at = &e.origin;
        let V::State(s) = env[cell] else { return self.fail("E420", "not a state cell", at) };
        if self.in_region {
            return self.fail("E451", "state is not accessible inside an in-tick loop", at);
        }
        if let Some(v) = self.reads.get(&s) {
            return Ok(V::Dyn(*v));
        }
        let label = Label::Exact(format!("{}/prev", self.states[s].id));
        let v = self.emit(Rhs::ReadPrev(s), self.states[s].ty.clone(), vec!["ReadState".into()], label, at)?;
        self.reads.insert(s, v);
        Ok(V::Dyn(v))
    }

    fn region(&mut self, init: &[(String, Expr)], max: u32, cond: Option<&Expr>, next: &[Expr], e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        if self.in_region {
            return self.fail("E451", "nested in-tick loops are not supported", at);
        }
        let mut atoms = vec![];
        for (i, (_, x)) in init.iter().enumerate() {
            let v = self.arg(i, x, env)?;
            atoms.push(self.atom(&v, x)?);
        }
        let outer = std::mem::take(&mut self.bindings);
        self.in_region = true;
        let scope = Scope { prefix: format!("{}/loop", self.base()), binder: None };
        let r = self.within(scope, |s| {
            let mut params = vec![];
            for (n, x) in init {
                let label = Label::Exact(format!("{}/{}", s.scope.prefix, escape(n)));
                let id = s.emit(Rhs::Argument, x.ty.clone(), vec![], label, at)?;
                params.push(id);
                env.push(V::Dyn(id));
            }
            let cond = match cond {
                Some(c) => {
                    s.scope.binder = Some("while".into());
                    let v = s.eval(c, env)?;
                    Some(s.atom(&v, c)?)
                }
                None => None,
            };
            let mut yields = vec![];
            for ((n, _), y) in init.iter().zip(next) {
                s.scope.binder = Some(format!("{n}-next"));
                let v = s.eval(y, env)?;
                yields.push(s.atom(&v, y)?);
            }
            Ok((params, cond, yields))
        });
        self.in_region = false;
        let body = std::mem::replace(&mut self.bindings, outer);
        let (params, cond, yields) = r?;
        let label = self.role("loop-region");
        let region = self.emit(Rhs::Region { max, init: atoms, params, body, cond, yields }, e.ty.clone(), vec![], label, at)?;
        let mut out = vec![];
        for (i, (n, x)) in init.iter().enumerate() {
            let label = self.role(&format!("loop-{}", escape(n)));
            out.push((n.clone(), V::Dyn(self.emit(Rhs::Project(region, i), x.ty.clone(), vec![], label, at)?)));
        }
        Ok(if out.len() == 1 { out.remove(0).1 } else { V::Rec(out.into_iter().collect()) })
    }
}
