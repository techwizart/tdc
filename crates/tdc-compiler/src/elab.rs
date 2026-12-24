//! Elaboration: evaluates static forms, instantiates functions and loops, and emits ANF.
//!
//! Identity rules (specification §11): an explicit `:id`/`:key` or the local binder names a value;
//! function calls and keyed loops add an instance prefix. Anonymous pure operations use a role
//! (`h/mul`); only when a role repeats under one binder is it qualified by its operand position.
//! Line numbers and iteration counts are never part of an identity.
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use tdc_ir::graph::INSIDE;
use tdc_ir::ir::*;
use tdc_schema::schema::{ParKind, Target, nearest};
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::expand::Budget;
use tdc_syntax::syntax::Origin;
use tdc_types::scalar::{Lit, apply, role};
use tdc_types::types::*;

#[derive(Clone, Debug)]
enum V {
    Lit(Lit),
    Kw(String),
    Qty(Dim, f32),
    List(Vec<V>),
    Rec(BTreeMap<String, V>),
    Dyn(VId),
    Port(VId, u32),
    Ref(VId),
    Param(VId, String),
    Driver(PVal),
    Empty,
    Fn(Rc<Closure>),
    State(usize),
    Ports(Vec<VId>),
    Outputs(Vec<(String, V)>),
    /// What the body of a component gives, with the component.
    Comp(Rc<Home>, Box<V>),
}

impl V {
    /// The value without the component that it comes from.
    fn plain(self) -> V {
        match self {
            V::Comp(_, v) => v.plain(),
            v => v,
        }
    }
    fn peel(&self) -> &V {
        match self {
            V::Comp(_, v) => v.peel(),
            v => v,
        }
    }
}

/// A component of the program. Its operator is made at once if the program says something about it, else when something refers to it.
#[derive(Debug)]
struct Home {
    path: String,
    class: Option<String>,
    origin: Rc<Origin>,
}

#[derive(Debug)]
enum Closure {
    Lambda { env: Vec<V>, body: Rc<Expr> },
    Global(Gid),
}

/// Pending name of a binding, resolved once every sibling is known.
#[derive(Clone, Debug)]
enum Label {
    Exact(String),
    Role { base: String, role: String, pos: String, keyed: bool },
}

#[derive(Clone, Debug)]
struct Scope {
    prefix: String,
    binder: Option<String>,
}

struct Elab<'a> {
    unit: &'a Unit,
    target: &'a Target,
    budget: &'a Budget,
    steps: usize,
    bindings: Vec<Binding>,
    labels: HashMap<VId, Label>,
    states: Vec<StateCell>,
    reads: HashMap<usize, VId>,
    next_id: VId,
    scope: Scope,
    /// Operand position inside the current definition, with map keys.
    pos: Vec<String>,
    calls: Vec<Span>,
    duplicates: Vec<(String, u32)>,
    /// Path of the innermost `clone`. Copies of one argument in different clones are intentional.
    clone: String,
    owners: HashMap<String, u32>,
    used: HashMap<String, Span>,
    globals: HashMap<Gid, V>,
    forwards: HashMap<VId, V>,
    externs: BTreeMap<String, Extern>,
    /// Operators of components, by path.
    homes: HashMap<String, VId>,
    /// Paths of all components so far, and whether they have options or controls.
    places: HashMap<String, bool>,
    in_region: bool,
    independent: std::collections::BTreeSet<String>,
    warnings: Vec<Diagnostic>,
}

pub fn elaborate(unit: &Unit, patch: &Gid, target: &Target, budget: &Budget) -> Res<(Program, Vec<Diagnostic>)> {
    let f = unit.patches.get(patch).ok_or_else(|| Diagnostic::error("E201", format!("no patch named `{}`", patch.name.text)))?;
    let mut e = Elab {
        unit,
        target,
        budget,
        steps: 0,
        bindings: vec![],
        labels: HashMap::new(),
        states: vec![],
        reads: HashMap::new(),
        next_id: 0,
        scope: Scope { prefix: patch.name.text.clone(), binder: None },
        pos: vec![],
        calls: vec![],
        duplicates: vec![],
        clone: String::new(),
        owners: HashMap::new(),
        used: HashMap::new(),
        globals: HashMap::new(),
        forwards: HashMap::new(),
        externs: BTreeMap::new(),
        homes: HashMap::new(),
        places: HashMap::new(),
        in_region: false,
        independent: Default::default(),
        warnings: vec![],
    };
    let mut env = vec![];
    for (n, t) in &f.params {
        if t.is_static() {
            return Err(Diagnostic::error("E210", format!("patch input `{n}` must be a signal or a native output, found {t}")).at(&f.span));
        }
        let label = Label::Exact(format!("{}/{}", patch.name.text, escape(n)));
        let effects = vec!["ReadInput".to_string()];
        env.push(V::Dyn(e.emit(
            Rhs::Input(n.clone()),
            t.clone(),
            effects,
            label,
            &Rc::new(Origin { span: f.span.clone(), ..Origin::default() }),
        )?));
    }
    let V::Outputs(outs) = e.body(f, env)? else { return Err(Diagnostic::error("E103", "a patch must end with `outputs`").at(&f.span)) };
    e.finish(patch, outs)
}

impl Elab<'_> {
    fn step(&mut self, at: &Rc<Origin>) -> Res<()> {
        self.steps += 1;
        if self.steps > self.budget.steps {
            return Err(Diagnostic::error("E121", format!("static evaluation exceeds {} steps", self.budget.steps)).at(&at.span));
        }
        Ok(())
    }

    fn fail<T>(&self, code: &str, m: impl Into<String>, at: &Rc<Origin>) -> Res<T> {
        let mut d = Diagnostic::error(code, m).at(&at.span).path(&self.base());
        d.macro_stack = at.stack.clone();
        for c in self.calls.iter().rev().take(4) {
            d = d.label(c, "instantiated here");
        }
        Err(d)
    }

    fn base(&self) -> String {
        match &self.scope.binder {
            Some(b) => format!("{}/{}", self.scope.prefix, escape(b)),
            None => self.scope.prefix.clone(),
        }
    }

    /// Name of a value that has its own identity: explicit id, direct binder, or role.
    fn named(&self, id: Option<&str>, role: &str) -> Label {
        match id {
            Some(id) => Label::Exact(format!("{}/{}", self.scope.prefix, escape(id))),
            None if self.pos.is_empty() && self.scope.binder.is_some() => Label::Exact(self.base()),
            None => self.role(role),
        }
    }

    fn role(&self, role: &str) -> Label {
        Label::Role { base: self.base(), role: role.into(), pos: self.pos.join("."), keyed: self.pos.iter().any(|p| p.starts_with('[')) }
    }

    fn emit(&mut self, rhs: Rhs, ty: Ty, effects: Vec<String>, label: Label, at: &Rc<Origin>) -> Res<VId> {
        if self.bindings.len() >= self.budget.nodes {
            return self.fail("E121", format!("the graph exceeds {} values", self.budget.nodes), at);
        }
        if let Label::Exact(p) = &label {
            if let Some(first) = self.used.get(p) {
                let direct = self.calls.is_empty();
                let code = if direct && matches!(rhs, Rhs::Native(_)) { "E202" } else { "E223" };
                let m = if code == "E202" {
                    format!("identifier `{p}` is already used")
                } else {
                    format!("two values would share the path `{p}`; give each instance its own `let` name or key")
                };
                let first = first.clone();
                return self.fail(code, m, at).map_err(|d: Box<Diagnostic>| d.label(&first, "first use"));
            }
            self.used.insert(p.clone(), at.span.clone());
        }
        let id = self.next_id;
        self.next_id += 1;
        self.labels.insert(id, label);
        self.bindings.push(Binding { id, path: String::new(), ty, effects, rhs, origin: at.clone(), calls: self.calls.clone() });
        Ok(id)
    }

    /// Refuses implicit duplication of state or effects by a macro (specification §5.5).
    fn unique_effect(&mut self, what: &str, at: &Rc<Origin>) -> Res<()> {
        for (group, copy) in self.duplicates.clone() {
            let owner = *self.owners.entry(format!("{group}@{}", self.clone)).or_insert(copy);
            if owner != copy {
                return self.fail("E122", format!("a macro inserts this argument more than once, which would duplicate {what}; bind it with `let`, or use `(clone \"key\" ...)`"), at);
            }
        }
        if self.in_region {
            return self.fail("E451", format!("{what} is not allowed inside an in-tick loop"), at);
        }
        Ok(())
    }

    fn state(&mut self, cell: StateCell, at: &Rc<Origin>) -> Res<usize> {
        self.unique_effect("a state cell", at)?;
        let key = format!("state:{}", cell.id);
        if let Some(first) = self.used.get(&key) {
            let first = first.clone();
            let id = cell.id.clone();
            return self
                .fail("E223", format!("two state cells would share the identity `{id}`; give each instance its own `let` name or key"), at)
                .map_err(|d: Box<Diagnostic>| d.label(&first, "first use"));
        }
        self.used.insert(key, at.span.clone());
        self.states.push(cell);
        Ok(self.states.len() - 1)
    }

    fn atom(&self, v: &V, e: &Expr) -> Res<Atom> {
        match v.peel() {
            V::Dyn(i) => Ok(Atom::Val(*i)),
            V::Port(i, 0) => Ok(Atom::Val(*i)),
            V::Lit(l) => {
                let direct = matches!(e.kind, Kind::F32(_) | Kind::F64(_) | Kind::Int(_) | Kind::Bool(_) | Kind::Str(_));
                Ok(Atom::Lit(l.clone(), direct.then(|| e.origin.clone())))
            }
            V::Kw(k) => Ok(Atom::Lit(Lit::Str(k.clone()), matches!(e.kind, Kind::Kw(_)).then(|| e.origin.clone()))),
            V::Qty(_, x) => Ok(Atom::Lit(Lit::F32(*x), None)),
            _ => self.fail("E210", format!("a value of type {} cannot be used here", e.ty), &e.origin),
        }
    }

    fn at<T>(&mut self, pos: impl Into<String>, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        self.pos.push(pos.into());
        let r = f(self);
        self.pos.pop();
        r
    }

    /// Evaluates operand `i` of the current form.
    fn arg(&mut self, i: usize, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        self.raw_arg(i, e, env).map(V::plain)
    }

    /// Like `arg`, for forms that pass a value on: a component stays recognizable.
    fn raw_arg(&mut self, i: usize, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        self.at(i.to_string(), |s| s.eval(e, env))
    }

    fn within<T>(&mut self, scope: Scope, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let old = std::mem::replace(&mut self.scope, scope);
        let pos = std::mem::take(&mut self.pos);
        let r = f(self);
        self.scope = old;
        self.pos = pos;
        r
    }

    fn body(&mut self, f: &Func, mut env: Vec<V>) -> Res<V> {
        let mut cells = vec![];
        for s in &f.states {
            let prefix = self.base();
            let name = s.key.clone().unwrap_or_else(|| s.name.clone());
            let mut e2 = env.clone();
            let scope = Scope { prefix: self.scope.prefix.clone(), binder: Some(format!("{}-init", s.name)) };
            let v = self.within(scope, |x| x.eval(&s.init, &mut e2))?;
            let init = self.atom(&v, &s.init)?;
            let cell = StateCell {
                id: format!("{prefix}/{}", escape(&name)),
                ty: s.init.ty.clone(),
                init,
                next: None,
                implicit: false,
                origin: s.origin.clone(),
            };
            let i = self.state(cell, &s.origin)?;
            cells.push(i);
            env.push(V::State(i));
        }
        self.writes(&f.nexts, &mut env)?;
        let v = self.eval(&f.body, &mut env)?;
        for i in cells {
            if self.states[i].next.is_none() {
                let (id, at) = (self.states[i].id.clone(), self.states[i].origin.clone());
                return self.fail("E420", format!("state `{id}` has no `next` on the active path; hold it with `(next s (prev s))`"), &at);
            }
        }
        Ok(v)
    }

    fn writes(&mut self, nexts: &[Next], env: &mut Vec<V>) -> Res<()> {
        for n in nexts {
            let V::State(i) = env[n.state] else { return self.fail("E420", "not a state cell", &n.origin) };
            let scope = Scope { prefix: self.states[i].id.clone(), binder: Some("next".into()) };
            let v = self.within(scope, |s| s.eval(&n.value, env))?;
            let a = self.atom(&v, &n.value)?;
            if self.states[i].next.is_some() {
                let id = self.states[i].id.clone();
                return self.fail("E420", format!("state `{id}` is written twice in one tick"), &n.origin);
            }
            self.states[i].next = Some(a);
        }
        Ok(())
    }

    fn call(&mut self, id: &Gid, args: Vec<V>, at: &Rc<Origin>) -> Res<V> {
        let f = self.unit.fns.get(id).ok_or_else(|| Diagnostic::error("E201", format!("function `{id}` is not available")).at(&at.span))?;
        if self.calls.len() >= 256 {
            return self.fail("E121", "calls nest deeper than 256", at);
        }
        // Only a binder or an explicit id opens a path segment. Colliding instances are rejected (E223).
        let prefix = self.base();
        self.calls.push(at.span.clone());
        // The operand position continues into the call: repeated calls stay distinguishable.
        let old = std::mem::replace(&mut self.scope, Scope { prefix, binder: None });
        let r = self.body(f, args);
        self.scope = old;
        self.calls.pop();
        r
    }

    fn apply(&mut self, f: &V, args: Vec<V>, at: &Rc<Origin>) -> Res<V> {
        let V::Fn(c) = f else { return self.fail("E210", "not a function", at) };
        match &**c {
            Closure::Global(id) => self.call(id, args, at),
            Closure::Lambda { env, body } => {
                let mut env = env.clone();
                env.extend(args);
                self.eval(body, &mut env)
            }
        }
    }

    /// Stable label of a collection item, taken from its data rather than its position.
    fn item_key(&mut self, v: &V, i: usize, at: &Rc<Origin>) -> String {
        let text = match v.peel() {
            V::Lit(l) => Some(l.to_string()),
            V::Kw(k) => Some(k.clone()),
            V::Dyn(d) | V::Port(d, _) | V::Ref(d) => match &self.labels[d] {
                Label::Exact(p) => Some(p.rsplit('/').next().unwrap_or(p).to_string()),
                Label::Role { base, role, pos, .. } => Some(format!("{base}/{role}@{pos}")),
            },
            V::Rec(r) => ["key", "id", "name", "first"].iter().find_map(|k| r.get(*k).cloned()).map(|x| self.item_key(&x, i, at)),
            _ => None,
        };
        text.unwrap_or_else(|| {
            self.warnings.push(
                *Diagnostic::warning("W312", "collection items have no key field; derived values are identified by position").at(&at.span),
            );
            format!("#{i}")
        })
    }

    fn each(&mut self, f: &V, xs: &[V], at: &Rc<Origin>) -> Res<Vec<V>> {
        let mut out = vec![];
        for (i, x) in xs.iter().enumerate() {
            let k = self.item_key(x, i, at);
            out.push(self.at(format!("[{}]", escape(&k)), |s| s.apply(f, vec![x.clone()], at))?);
        }
        Ok(out)
    }

    fn op_of(&self, v: &V, e: &Expr) -> Res<VId> {
        match v.peel() {
            V::Dyn(i) | V::Port(i, _) | V::Ref(i) => Ok(*i),
            _ => self.fail("E210", "expected an operator", &e.origin),
        }
    }

    fn port(&self, v: &V, e: &Expr) -> Res<PortRef> {
        match v.peel() {
            V::Dyn(i) => Ok(PortRef { node: *i, out: 0 }),
            V::Port(i, o) => Ok(PortRef { node: *i, out: *o }),
            _ => self.fail("E320", "a wire needs an operator output", &e.origin),
        }
    }

    fn prim(&mut self, op: &str, args: Vec<(V, &Expr)>, ty: &Ty, at: &Rc<Origin>) -> Res<V> {
        let dynamic = args.iter().any(|a| matches!(a.0, V::Dyn(_) | V::Port(..)));
        if !dynamic {
            let lits = args.iter().map(|(v, e)| match v {
                V::Lit(l) => Ok(l.clone()),
                V::Kw(k) => Ok(Lit::Str(k.clone())),
                V::Qty(_, x) => Ok(Lit::F32(*x)),
                _ => self.fail("E210", format!("`{op}` is not defined for {}", e.ty), at),
            });
            let lits = lits.collect::<Res<Vec<_>>>()?;
            return match apply(op, &lits) {
                Ok(l) if l.finite() => Ok(match args.first().map(|a| &a.0) {
                    Some(V::Qty(d, _)) if matches!(ty, Ty::Unit(_)) => V::Qty(*d, l.f64().expect("quantities are numbers") as f32),
                    _ => V::Lit(l),
                }),
                Ok(l) => self.fail("E212", format!("`{op}` produces the non-finite value {l}"), at),
                Err(m) => self.fail("E212", m, at),
            };
        }
        let atoms = args.iter().map(|(v, e)| self.atom(v, e)).collect::<Res<Vec<_>>>()?;
        // A contract that static operands already violate is an error even if another operand is a signal.
        match (op, atoms.as_slice()) {
            ("/" | "mod", [_, Atom::Lit(d, _)]) if d.f64() == Some(0.0) => return self.fail("E212", "division by a static zero", at),
            ("clamp", [_, Atom::Lit(lo, _), Atom::Lit(hi, _)]) if lo.f64() > hi.f64() => {
                return self.fail("E212", "clamp bounds are not ordered", at);
            }
            _ => {}
        }
        let label = self.role(role(op));
        Ok(V::Dyn(self.emit(Rhs::Prim(op.into(), atoms), ty.clone(), vec![], label, at)?))
    }

    fn lit(&self, v: &V, e: &Expr) -> Res<Lit> {
        match v.peel() {
            V::Lit(l) => Ok(l.clone()),
            V::Kw(k) => Ok(Lit::Str(k.clone())),
            V::Qty(_, x) => Ok(Lit::F32(*x)),
            _ => self.fail("E221", "expected a value known at build time", &e.origin),
        }
    }

    fn text(&self, v: &V, e: &Expr) -> Res<String> {
        match self.lit(v, e)? {
            Lit::Str(s) => Ok(s),
            l => self.fail("E210", format!("expected a string, found {l}"), &e.origin),
        }
    }

    fn eval(&mut self, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        self.step(&e.origin)?;
        let dup = e.origin.duplicate.clone();
        if let Some(d) = &dup {
            self.duplicates.push(d.clone());
        }
        let depth = env.len();
        let r = self.eval_kind(e, env);
        env.truncate(depth);
        if dup.is_some() {
            self.duplicates.pop();
        }
        r
    }

    fn eval_kind(&mut self, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        Ok(match &e.kind {
            Kind::Bool(b) => V::Lit(Lit::Bool(*b)),
            Kind::Int(i) => V::Lit(Lit::Int(*i)),
            Kind::F32(f) => V::Lit(Lit::F32(*f)),
            Kind::F64(f) => V::Lit(Lit::F64(*f)),
            Kind::Str(s) => V::Lit(Lit::Str(s.clone())),
            Kind::Kw(k) => V::Kw(k.clone()),
            Kind::Local(i) => env[*i].clone(),
            Kind::Global(id) => {
                if let Some(v) = self.globals.get(id) {
                    return Ok(v.clone());
                }
                let d = &self.unit.defs[id];
                let v = self.within(Scope { prefix: id.to_string(), binder: None }, |s| s.eval(d, &mut vec![]))?;
                self.globals.insert(id.clone(), v.clone());
                v
            }
            Kind::FnRef(id) => V::Fn(Rc::new(Closure::Global(id.clone()))),
            Kind::Lambda(_, body) => V::Fn(Rc::new(Closure::Lambda { env: env.clone(), body: body.clone() })),
            Kind::Let(bs, nexts, body) => {
                let outer = Scope { prefix: self.base(), binder: None };
                for (n, x) in bs {
                    let scope = Scope {
                        prefix: if self.scope.binder.is_some() { outer.prefix.clone() } else { self.scope.prefix.clone() },
                        binder: Some(n.clone()),
                    };
                    let old = std::mem::replace(&mut self.scope, scope);
                    let pos = std::mem::take(&mut self.pos);
                    let v = self.eval(x, env);
                    self.scope = old;
                    self.pos = pos;
                    env.push(v?);
                }
                self.writes(nexts, env)?;
                self.eval(body, env)?
            }
            Kind::Letrec(bs, body) => {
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
                        origin: at.clone(),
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
                self.eval(body, env)?
            }
            Kind::Call(id, args) => {
                let v = args.iter().enumerate().map(|(i, a)| self.raw_arg(i, a, env)).collect::<Res<Vec<_>>>()?;
                self.call(id, v, at)?
            }
            Kind::Apply(f, args) => {
                let f = self.eval(f, env)?.plain();
                let v = args.iter().enumerate().map(|(i, a)| self.raw_arg(i, a, env)).collect::<Res<Vec<_>>>()?;
                self.apply(&f, v, at)?
            }
            Kind::If(c, a, b) => match self.arg(0, c, env)? {
                V::Lit(Lit::Bool(true)) => self.eval(a, env)?,
                V::Lit(Lit::Bool(false)) => self.eval(b, env)?,
                _ => return self.fail("E221", "an `if` condition must be static", at),
            },
            Kind::For { xs, key, body } => {
                let V::List(items) = self.arg(0, xs, env)? else { return self.fail("E221", "a loop needs a static collection", at) };
                let base = if self.scope.binder.is_some() { self.base() } else { format!("{}/for", self.scope.prefix) };
                let mut seen = BTreeMap::new();
                let mut out = vec![];
                for x in items {
                    env.push(x);
                    let k = self.eval(key, env)?.plain();
                    let k = match &k {
                        V::Lit(Lit::Int(i)) => format!("i:{i}"),
                        V::Lit(Lit::Str(s)) => format!("s:{}", escape(s)),
                        V::Kw(s) => format!("k:{}", escape(s)),
                        _ => return self.fail("E221", "a loop key must be static", &key.origin),
                    };
                    if seen.insert(k.clone(), ()).is_some() {
                        return self.fail("E202", format!("loop key `{k}` is used twice"), &key.origin);
                    }
                    let scope = Scope { prefix: format!("{base}/{k}"), binder: None };
                    let old = std::mem::replace(&mut self.scope, scope);
                    let v = self.eval(body, env);
                    self.scope = old;
                    out.push(v?);
                    env.pop();
                }
                V::List(out)
            }
            Kind::Record(v) => V::Rec(v.iter().map(|(k, x)| Ok((k.clone(), self.at(k.clone(), |s| s.eval(x, env))?))).collect::<Res<_>>()?),
            Kind::List(v) => V::List(v.iter().enumerate().map(|(i, x)| self.raw_arg(i, x, env)).collect::<Res<_>>()?),
            Kind::Get(r, k) => match self.arg(0, r, env)? {
                V::Rec(m) => {
                    m.get(k).cloned().ok_or_else(|| Diagnostic::error("E201", format!("record has no field `:{k}`")).at(&at.span))?
                }
                _ => return self.fail("E210", "expected a record", at),
            },
            Kind::Prev(i) => {
                let V::State(s) = env[*i] else { return self.fail("E420", "not a state cell", at) };
                if self.in_region {
                    return self.fail("E451", "state is not accessible inside an in-tick loop", at);
                }
                if let Some(v) = self.reads.get(&s) {
                    return Ok(V::Dyn(*v));
                }
                let label = Label::Exact(format!("{}/prev", self.states[s].id));
                let v = self.emit(Rhs::ReadPrev(s), self.states[s].ty.clone(), vec!["ReadState".into()], label, at)?;
                self.reads.insert(s, v);
                V::Dyn(v)
            }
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
            Kind::Component(c) => {
                let base = match &c.id {
                    Some(x) => {
                        let v = self.at("id", |s| s.eval(x, env))?;
                        let t = self.text(&v, x)?;
                        if t.is_empty() {
                            return self.fail("E202", "the id of a component cannot be empty", &x.origin);
                        }
                        format!("{}/{}", self.scope.prefix, escape(&t))
                    }
                    None => self.base(),
                };
                let home = Home { path: format!("{base}/{INSIDE}"), class: c.class.clone(), origin: at.clone() };
                let depth = env.len();
                // Directly in the patch it is the component of the whole project.
                if !base.contains('/') && self.calls.is_empty() && !c.controls.is_empty() && !c.named {
                    let own = self.component(&home, c, env);
                    let r = own.and_then(|()| self.eval(&c.body, env));
                    env.truncate(depth);
                    return r;
                }
                if !base.contains('/') {
                    return self.fail("E103", "a component takes its name from `let`: write `[name (component ...)]`", at);
                }
                // Inside another component, but without a name of its own.
                if c.named && base.ends_with(INSIDE) {
                    return self.fail("E103", "a component takes its name from `let` or from `:id`: write `[name (component ...)]`", at);
                }
                let special = c.named || !c.controls.is_empty();
                if self.places.insert(home.path.clone(), special).is_some_and(|before| before || special) {
                    return self.fail("E202", format!("two components would have the path `{base}`; give each its own name or `:id`"), at);
                }
                let scope = Scope { prefix: home.path.clone(), binder: None };
                let own = self.component(&home, c, env);
                let r = own.and_then(|()| self.within(scope, |s| s.eval(&c.body, env)));
                env.truncate(depth);
                V::Comp(Rc::new(home), Box::new(r?.plain()))
            }
            Kind::TdExpr { reads, body } => {
                let mut r: Vec<(String, VId)> = vec![];
                let mut inner = BTreeMap::new();
                for (i, (k, x)) in reads.iter().enumerate() {
                    match self.arg(i, x, env)? {
                        V::Driver(PVal::TdExpr { reads, body }) => {
                            let prefix = format!("{k}/");
                            r.extend(reads.into_iter().map(|(k, v)| (format!("{prefix}{k}"), v)));
                            inner.insert(k.clone(), crate::controls::rename(&body, &prefix));
                        }
                        V::Driver(_) => return self.fail("E610", "an expression can only use another `td-expr` or a control", &x.origin),
                        v => r.push((k.clone(), self.op_of(&v, x)?)),
                    }
                }
                V::Driver(PVal::TdExpr { reads: r, body: crate::controls::insert(body, &inner) })
            }
            Kind::PyExpr { asset, reads, reason } => {
                let mut r = vec![];
                for (i, x) in reads.iter().enumerate() {
                    match self.arg(i, x, env)? {
                        V::Param(o, p) => r.push((o, p)),
                        V::Ref(o) => r.push((o, String::new())),
                        _ => return self.fail("E610", "a declared read is `(param (ref op) :Name)` or `(ref op)`", &x.origin),
                    }
                }
                V::Driver(PVal::PyExpr { asset: asset.clone(), reads: r, reason: reason.clone() })
            }
            Kind::Op(class, a) => self.operator(class, a, e, env)?,
            Kind::Foreign(id, inputs, key, uniforms) => {
                let x = self.unit.externs[id].clone();
                let mut ports = vec![];
                for (i, p) in inputs.iter().enumerate() {
                    let v = self.arg(i, p, env)?;
                    ports.push(self.port(&v, p)?);
                }
                let mut us = vec![];
                for (n, u) in uniforms {
                    let v = self.at(n.clone(), |s| s.eval(u, env))?.plain();
                    us.push((
                        n.clone(),
                        match &v {
                            V::List(items) => items.iter().map(|x| self.pval(x, u)).collect::<Res<Vec<_>>>()?,
                            v => vec![self.pval(v, u)?],
                        },
                    ));
                }
                let id_text = match key {
                    Some(k) => {
                        let v = self.at("id", |s| s.eval(k, env))?;
                        Some(self.text(&v, k)?)
                    }
                    None => None,
                };
                self.unique_effect("foreign code", at)?;
                let label = self.named(id_text.as_deref(), &id.name.text);
                let effects = x.effects.clone();
                self.externs.insert(id.to_string(), x);
                V::Dyn(self.emit(
                    Rhs::Foreign { contract: id.to_string(), inputs: ports, uniforms: us },
                    e.ty.clone(),
                    effects,
                    label,
                    at,
                )?)
            }
            Kind::Iterate { init, max, cond, next } => self.region(init, *max, cond.as_deref(), next, e, env)?,
            Kind::Builtin(name, args, kw) => self.builtin(name, args, kw, e, env)?,
        })
    }

    /// Makes the operator of a component, which holds its parameters and controls, and puts the names for the body into the environment.
    fn component(&mut self, home: &Home, c: &Component, env: &mut Vec<V>) -> Res<()> {
        if c.controls.is_empty() && !c.named {
            return Ok(());
        }
        let at = &home.origin;
        let mut list = vec![];
        for k in &c.controls {
            let (mut lits, mut choices) = (vec![], vec![]);
            for (i, x) in k.args.iter().enumerate() {
                match self.arg(i, x, env)? {
                    V::List(v) => choices = v.iter().map(|c| self.text(c, x)).collect::<Res<_>>()?,
                    v => lits.push(self.lit(&v, x)?),
                }
            }
            match crate::controls::describe(k, &lits, &choices) {
                Ok(v) => list.push(v),
                Err(m) => return Err(Diagnostic::error("E211", m).at(&k.span)),
            }
        }
        let id = self.home(home)?;
        let read = |p: String| V::Driver(PVal::TdExpr { reads: vec![("c".into(), id)], body: PyAst::Param("c".into(), p) });
        env.extend(c.controls.iter().filter(|k| !k.binder.is_empty()).map(|k| match crate::controls::parts(k.kind) {
            [] => read(k.name.clone()),
            parts => V::Rec(parts.iter().map(|p| (p.to_string(), read(format!("{}{p}", k.name)))).collect()),
        }));
        if c.bound {
            env.push(V::Ref(id));
        }
        // Its parameters may read its controls, so the operator exists before their values.
        let mut params = vec![];
        if !list.is_empty() {
            let text = serde_json::Value::from(list).to_string();
            params.push((tdc_ir::graph::CONTROLS.to_string(), PVal::Set(Atom::Lit(Lit::Str(text), None)), at.clone()));
        }
        let class = self.home_class(home)?;
        let name = home.path.trim_end_matches(INSIDE).trim_end_matches('/');
        let (prefix, binder) = name.rsplit_once('/').unwrap_or((name, ""));
        let scope = Scope { prefix: prefix.into(), binder: Some(tdc_ir::ir::unescape(binder)) };
        let inputs = match &c.inputs {
            Some(x) => {
                let all = self.wires(x, env)?;
                if (1..all.len()).any(|i| all[..i].contains(&all[i])) {
                    let m = "`:inputs` of a component names an operator twice; one connector serves every reader in it";
                    return self.fail("E202", m, &x.origin);
                }
                all
            }
            None => vec![],
        };
        let own = self.within(scope, |s| {
            let one = |(k, x): &(String, Expr)| {
                let v = s.at(k.clone(), |s| s.eval(x, env))?;
                s.menu(&class, k, &v, x)?;
                Ok((k.clone(), s.pval(&v, x)?, x.origin.clone()))
            };
            c.params.iter().map(one).collect::<Res<Vec<_>>>()
        })?;
        params.extend(own);
        // What its parameters need stands before it, what is in it comes after it.
        let i = self.bindings.iter().position(|b| b.id == id).expect("just made");
        let mut made = self.bindings.remove(i);
        if let Rhs::Native(n) = &mut made.rhs {
            (n.params, n.inputs) = (params, inputs);
        }
        self.bindings.push(made);
        Ok(())
    }

    fn home_class(&self, home: &Home) -> Res<String> {
        let rule = || self.target.adapters.lowering.get("component").map(|r| r.class.clone());
        home.class.clone().or_else(rule).map_or_else(|| self.fail("E460", "no rule for `component`", &home.origin), Ok)
    }

    /// The operator of a component.
    fn home(&mut self, home: &Home) -> Res<VId> {
        if let Some(id) = self.homes.get(&home.path) {
            return Ok(*id);
        }
        let class = self.home_class(home)?;
        let n = Native { class: class.clone(), inputs: vec![], params: vec![], after: vec![], resource: None };
        let id = self.emit(Rhs::Native(n), Ty::Op(class), vec![], Label::Exact(home.path.clone()), &home.origin)?;
        self.homes.insert(home.path.clone(), id);
        Ok(id)
    }

    /// Value of a parameter.
    fn pval(&mut self, v: &V, x: &Expr) -> Res<PVal> {
        Ok(match v.peel() {
            V::Ref(i) => PVal::Ref(*i),
            V::List(all) => {
                let one = |v: &V| if let V::Ref(i) = v.peel() { Some(*i) } else { None };
                match all.iter().map(one).collect::<Option<Vec<_>>>() {
                    Some(v) if v.is_empty() => {
                        return self.fail("E210", "the list names no operator; leave the parameter out instead", &x.origin);
                    }
                    Some(v) if v.len() == 1 => PVal::Ref(v[0]),
                    Some(v) => PVal::Refs(v),
                    None => return self.fail("E210", "a list in a parameter holds only references, `(ref x)`", &x.origin),
                }
            }
            V::Driver(d) => d.clone(),
            v => PVal::Set(self.atom(v, x)?),
        })
    }

    /// Value of `:inputs`.
    fn wires(&mut self, x: &Expr, env: &mut Vec<V>) -> Res<Vec<Option<tdc_ir::ir::PortRef>>> {
        let V::List(v) = self.at("in", |s| s.eval(x, env))?.plain() else {
            return self.fail("E320", "`:inputs` must be a static list of wires", &x.origin);
        };
        let mut inputs = vec![];
        for (i, w) in v.iter().enumerate() {
            let src = if let Kind::List(items) = &x.kind { items.get(i).unwrap_or(x) } else { x };
            inputs.push(if matches!(w.peel(), V::Empty) { None } else { Some(self.port(w, src)?) });
        }
        Ok(inputs)
    }

    fn operator(&mut self, class: &str, a: &OpArgs, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        let id = match &a.id {
            Some(x) => {
                let v = self.at("id", |s| s.eval(x, env))?;
                let t = self.text(&v, x)?;
                if t.is_empty() {
                    return self.fail("E202", "an operator id cannot be empty", &x.origin);
                }
                Some(t)
            }
            None => None,
        };
        let inputs = match &a.inputs {
            Some(x) => self.wires(x, env)?,
            None => vec![],
        };
        let mut params = vec![];
        for (k, x) in &a.params {
            let v = self.at(k.clone(), |s| s.eval(x, env))?;
            self.menu(class, k, &v, x)?;
            let p = self.pval(&v, x)?;
            params.push((k.clone(), p, x.origin.clone()));
        }
        let mut after = vec![];
        if let Some(x) = &a.after {
            let V::List(v) = self.at("after", |s| s.eval(x, env))?.plain() else {
                return self.fail("E452", "`:after` is a list of operators", &x.origin);
            };
            for o in &v {
                after.push(self.op_of(o, x)?);
            }
        }
        let resource = match &a.resource {
            Some(x) => {
                let v = self.at("resource", |s| s.eval(x, env))?;
                Some(self.text(&v, x)?)
            }
            None => None,
        };
        let contract = self.target.adapters.classes.get(class);
        let mut effects = contract.map_or(vec!["Unknown".to_string()], |c| c.effects.clone());
        if contract.is_some_and(|c| c.stateful) {
            effects.push("ReadState".into());
        }
        if self.in_region {
            return self.fail("E451", "native operators are not allowed inside an in-tick loop", at);
        }
        if !effects.is_empty() {
            self.unique_effect("an operator with state or effects", at)?;
        }
        let label = self.named(id.as_deref(), class);
        let n = Native { class: class.into(), inputs, params, after, resource };
        Ok(V::Dyn(self.emit(Rhs::Native(n), e.ty.clone(), effects, label, at)?))
    }

    /// Compares a build-time menu key with the catalog. Only a closed menu rejects a value.
    fn menu(&mut self, class: &str, param: &str, v: &V, x: &Expr) -> Res<()> {
        let (V::Lit(Lit::Str(key)) | V::Kw(key)) = v.peel() else { return Ok(()) };
        let cat = &self.target.catalog;
        let Some(p) = cat.classes.get(class).and_then(|c| c.params.get(param)) else { return Ok(()) };
        if cat.reference(p).is_some() {
            if tdc_schema::resolve::is_pattern(key) {
                return Ok(());
            }
            let m = format!("{key:?} is no pattern of names for {class}.{param}; it has no `*` or another sign of one");
            return self.fail("E210", m, &x.origin).map_err(|d: Box<Diagnostic>| {
                d.fix("name operators with `(ref x)`, several as `[(ref a) (ref b)]`; then they are checked and follow a new name", None)
            });
        }
        let d = match &p.menu {
            Some(m) if m.values.contains(key) => return Ok(()),
            // A text field with a menu also takes several of the names, such as "P N".
            Some(m) if cat.kind(p) == ParKind::OpenMenu && key.contains(' ') && key.split(' ').all(|k| m.values.iter().any(|v| v == k)) => {
                return Ok(());
            }
            Some(m) if m.closed => {
                return self
                    .fail("E313", format!("{class}.{param} has no menu item {key:?}"), &x.origin)
                    .map_err(|d: Box<Diagnostic>| d.contract(&m.source));
            }
            Some(m) => {
                let d = Diagnostic::warning("W311", format!("{key:?} is not among the known items of {class}.{param}")).contract(&m.source);
                match nearest(key, m.values.iter().map(String::as_str)) {
                    Some(n) => d.fix(format!("did you mean {n:?}?"), Some(tdc_syntax::syntax::quote(&n))),
                    None => d,
                }
            }
            None if cat.kind(p) == ParKind::Menu => Diagnostic::warning("W312", format!("the menu items of {class}.{param} are unknown")),
            None => return Ok(()),
        };
        let d = *d.at(&x.origin.span);
        if !self.warnings.contains(&d) {
            self.warnings.push(d);
        }
        Ok(())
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

    fn builtin(&mut self, name: &str, args: &[Expr], kw: &[(String, Expr)], e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        // `assert` evaluates its condition first and its value only on success.
        if name == "assert" {
            return match self.arg(0, &args[0], env)? {
                V::Lit(Lit::Bool(true)) => self.eval(&args[2], env),
                _ => {
                    let m = self.arg(1, &args[1], env)?;
                    let m = self.text(&m, &args[1])?;
                    self.fail("E313", format!("assertion failed: {m}"), at)
                }
            };
        }
        if matches!(name, "ref" | "component") {
            let v = self.raw_arg(0, &args[0], env)?;
            return Ok(match (name, v) {
                ("component", V::Comp(home, _)) => V::Ref(self.home(&home)?),
                ("component", V::List(all)) => {
                    let mut out = vec![];
                    for v in all {
                        let V::Comp(home, _) = v else { return self.fail("E210", "this value does not come from a component", at) };
                        out.push(V::Ref(self.home(&home)?));
                    }
                    V::List(out)
                }
                ("component", _) => return self.fail("E210", "this value does not come from a component", at),
                (_, V::Comp(home, v)) => V::Comp(home, Box::new(V::Ref(self.op_of(&v, &args[0])?))),
                (_, v) => V::Ref(self.op_of(&v, &args[0])?),
            });
        }
        let v = args.iter().enumerate().map(|(i, a)| self.arg(i, a, env)).collect::<Res<Vec<_>>>()?;
        let list = |i: usize| {
            if let V::List(x) = &v[i] {
                Ok(x.clone())
            } else {
                Err(Diagnostic::error("E221", "expected a static collection").at(&args[i].origin.span))
            }
        };
        let int = |s: &Self, i: usize| match s.lit(&v[i], &args[i])? {
            Lit::Int(n) => Ok(n),
            _ => s.fail("E210", "expected an integer", &args[i].origin),
        };
        Ok(match name {
            "-" if v.len() == 1 => self.prim("neg", vec![(v[0].clone(), &args[0])], &e.ty, at)?,
            "+" | "-" | "*" | "/" | "min" | "max" | "mod" | "and" | "or" => {
                let mut acc = v[0].clone();
                for (i, x) in v.iter().enumerate().skip(1) {
                    let first = if i == 1 { &args[0] } else { e };
                    let ty = &e.ty;
                    acc = if i + 1 == v.len() {
                        self.prim(name, vec![(acc, first), (x.clone(), &args[i])], ty, at)?
                    } else {
                        self.at(format!("fold{i}"), |s| s.prim(name, vec![(acc, first), (x.clone(), &args[i])], ty, at))?
                    };
                }
                acc
            }
            "abs" | "neg" | "floor" | "sqrt" | "clamp" | "sin-cycle" | "cos-cycle" | "sin-rad" | "cos-rad" | "sin-deg" | "cos-deg"
            | "<" | "<=" | ">" | ">=" | "=" | "not=" | "not" | "select" | "f32" | "f64" | "int" => {
                self.prim(name, v.into_iter().zip(args).collect(), &e.ty, at)?
            }
            "lag" => {
                let mut tau = [0f32; 2];
                let mut key = None;
                for (k, x) in kw {
                    let y = self.at(k.clone(), |s| s.eval(x, env))?;
                    match (k.as_str(), &y) {
                        ("key", _) => key = Some(self.text(&y, x)?),
                        (_, V::Qty(Dim::Seconds, t)) if *t >= 0.0 && t.is_finite() => tau[usize::from(k == "release")] = *t,
                        _ => return self.fail("E210", format!("`:{k}` must be a finite, non-negative time"), &x.origin),
                    }
                }
                let input = self.atom(&v[0], &args[0])?;
                let label = self.named(key.as_deref(), "lag");
                let id = match &label {
                    Label::Exact(p) => p.clone(),
                    Label::Role { base, role, .. } => format!("{base}/{role}"),
                };
                let cell = StateCell {
                    id: id.clone(),
                    ty: e.ty.clone(),
                    init: Atom::Lit(Lit::F32(0.0), None),
                    next: None,
                    implicit: true,
                    origin: at.clone(),
                };
                let state = self.state(cell, at)?;
                let rhs = Rhs::Lag { state, input, attack: tau[0], release: tau[1] };
                V::Dyn(self.emit(
                    rhs,
                    e.ty.clone(),
                    vec!["ReadState".into(), "WriteNext".into(), "ReadTime".into()],
                    Label::Exact(id),
                    at,
                )?)
            }
            "resample" | "reduce" => {
                let V::Kw(p) = self.eval(&kw[0].1, env)? else { return self.fail("E210", "a policy is a keyword", at) };
                let a = self.atom(&v[0], &args[0])?;
                let label = self.role(name);
                V::Dyn(self.emit(Rhs::Prim(format!("{name}-{p}"), vec![a]), e.ty.clone(), vec!["ReadTime".into()], label, at)?)
            }
            "str" => {
                let mut s = String::new();
                for (x, a) in v.iter().zip(args) {
                    match self.lit(x, a)? {
                        Lit::Str(t) => s += &t,
                        l => s += &l.to_string(),
                    }
                }
                V::Lit(Lit::Str(s))
            }
            "range" => {
                let (lo, hi) = if v.len() == 1 { (0, int(self, 0)?) } else { (int(self, 0)?, int(self, 1)?) };
                let n = hi.checked_sub(lo).unwrap_or(i64::MAX).max(0) as usize;
                self.steps = self.steps.saturating_add(n);
                self.step(at)?;
                V::List((lo..hi).map(|i| V::Lit(Lit::Int(i))).collect())
            }
            "map" => V::List(self.each(&v[0], &list(1)?, at)?),
            "filter" => {
                let xs = list(1)?;
                let keep = self.each(&v[0], &xs, at)?;
                V::List(xs.into_iter().zip(keep).filter(|(_, k)| matches!(k.peel(), V::Lit(Lit::Bool(true)))).map(|x| x.0).collect())
            }
            "sort-by" => {
                let xs = list(1)?;
                let ks = self.each(&v[0], &xs, at)?;
                let mut rows: Vec<(Lit, V)> = ks.iter().zip(xs).map(|(k, x)| Ok((self.lit(k, &args[0])?, x))).collect::<Res<_>>()?;
                rows.sort_by(|a, b| match (&a.0, &b.0) {
                    (Lit::Int(x), Lit::Int(y)) => x.cmp(y),
                    (Lit::Str(x), Lit::Str(y)) => x.cmp(y),
                    (x, y) => x.f64().unwrap_or(0.0).total_cmp(&y.f64().unwrap_or(0.0)),
                });
                V::List(rows.into_iter().map(|r| r.1).collect())
            }
            "fold" => {
                let mut acc = v[1].clone();
                for (i, x) in list(2)?.into_iter().enumerate() {
                    let k = self.item_key(&x, i, at);
                    acc = self.at(format!("[{}]", escape(&k)), |s| s.apply(&v[0], vec![acc, x], at))?;
                }
                acc
            }
            "zip" => {
                let (a, b) = (list(0)?, list(1)?);
                if a.len() != b.len() {
                    return self.fail("E313", format!("`zip` needs lists of equal length, found {} and {}", a.len(), b.len()), at);
                }
                V::List(a.into_iter().zip(b).map(|(x, y)| V::Rec([("first".to_string(), x), ("second".to_string(), y)].into())).collect())
            }
            "concat" => {
                let mut out = vec![];
                for i in 0..v.len() {
                    out.extend(list(i)?);
                }
                V::List(out)
            }
            "reverse" => V::List(list(0)?.into_iter().rev().collect()),
            "count" => V::Lit(Lit::Int(list(0)?.len() as i64)),
            "at" => {
                let (xs, i) = (list(0)?, int(self, 1)?);
                match usize::try_from(i).ok().and_then(|i| xs.get(i)) {
                    Some(x) => x.clone(),
                    None => return self.fail("E313", format!("index {i} is outside a collection of {} items", xs.len()), at),
                }
            }
            "seconds" | "frames" | "samples" | "hz" | "degrees" | "radians" | "cycles" => {
                let d = Dim::ALL.iter().find(|d| d.0 == name).expect("listed").1;
                V::Qty(d, self.lit(&v[0], &args[0])?.f64().unwrap_or(0.0) as f32)
            }
            "magnitude" => match v[0] {
                V::Qty(_, x) => V::Lit(Lit::F32(x)),
                _ => return self.fail("E210", "expected a quantity", at),
            },
            "to-seconds" | "to-radians" | "to-degrees" | "to-cycles" => {
                let V::Qty(d, x) = v[0] else { return self.fail("E210", "expected a quantity", at) };
                let x = x as f64;
                let turns = match d {
                    Dim::Degrees => x / 360.0,
                    Dim::Radians => x / std::f64::consts::TAU,
                    _ => x,
                };
                let (to, y) = match name {
                    "to-radians" => (Dim::Radians, if d == Dim::Radians { x } else { turns * std::f64::consts::TAU }),
                    "to-degrees" => (Dim::Degrees, if d == Dim::Degrees { x } else { turns * 360.0 }),
                    "to-cycles" => (Dim::Cycles, turns),
                    _ => match kw.first() {
                        Some((_, r)) if d != Dim::Seconds => match self.eval(r, env)? {
                            V::Qty(Dim::Hz, r) if r > 0.0 => (Dim::Seconds, x / r as f64),
                            _ => return self.fail("E313", "a conversion rate must be positive", at),
                        },
                        _ => (Dim::Seconds, x),
                    },
                };
                V::Qty(to, y as f32)
            }
            "port" => {
                let n = self.op_of(&v[0], &args[0])?;
                let i = int(self, 1)?;
                let class = if let Ty::Op(c) = &args[0].ty { c.as_str() } else { "" };
                let known = self.target.adapters.classes.get(class).map(|c| c.outputs as i64);
                if i < 0 || known.is_some_and(|k| i >= k) {
                    return self.fail("E320", format!("{class} has {} output(s); index {i} is invalid", known.unwrap_or(0)), at);
                }
                V::Port(n, i as u32)
            }
            "param" => V::Param(self.op_of(&v[0], &args[0])?, self.text(&v[1], &args[1])?),
            "channel" => {
                let o = self.op_of(&v[0], &args[0])?;
                let k = self.lit(&v[1], &args[1])?;
                let label = self.role("channel");
                V::Dyn(self.emit(
                    Rhs::Prim("channel".into(), vec![Atom::Val(o), Atom::Lit(k, None)]),
                    Ty::sig(Ty::F32),
                    vec![],
                    label,
                    at,
                )?)
            }
            "cross" | "black-like" => {
                let a = v.iter().zip(args).map(|(x, a)| self.atom(x, a)).collect::<Res<Vec<_>>>()?;
                let label = self.role(name);
                V::Dyn(self.emit(Rhs::Prim(name.into(), a), e.ty.clone(), vec![], label, at)?)
            }
            "external" => {
                let n = self.text(&v[0], &args[0])?;
                // The name ends up in paths and generated references, so only operator path characters are accepted.
                if n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/') {
                    return self.fail("E104", "an external operator needs a plain name or absolute path", at);
                }
                if self.in_region {
                    return self.fail("E451", "native operators are not allowed inside an in-tick loop", at);
                }
                if !kw.is_empty() {
                    self.independent.insert(n.clone());
                }
                let path = format!("external:{}", escape(&n));
                if let Some(b) = self.bindings.iter().find(|b| matches!(&b.rhs, Rhs::External(x) if *x == n)) {
                    if b.ty != e.ty {
                        return self.fail("E210", format!("external `{n}` is used as both {} and {}", b.ty, e.ty), at);
                    }
                    return Ok(V::Dyn(b.id));
                }
                V::Dyn(self.emit(Rhs::External(n), e.ty.clone(), vec!["ReadInput".into()], Label::Exact(path), at)?)
            }
            "none" => V::Empty,
            "keep-observed" => V::Driver(PVal::KeepObserved),
            "reset-to-default" => V::Driver(PVal::ResetToDefault),
            "bind" => match &v[0] {
                V::Param(o, p) => V::Driver(PVal::Bind { target: *o, param: p.clone() }),
                _ => return self.fail("E210", "`bind` takes `(param (ref op) :Name)`", at),
            },
            "pulse" => V::Driver(PVal::Pulse),
            "separate-ports" => V::Ports(list(0)?.iter().map(|x| self.op_of(x, &args[0])).collect::<Res<_>>()?),
            "op-class" | "op-family" | "op-id" => {
                let mut o = self.op_of(&v[0], &args[0])?;
                while let Some(V::Dyn(t) | V::Port(t, _)) = self.forwards.get(&o) {
                    o = *t;
                }
                let b = self
                    .bindings
                    .iter()
                    .find(|b| b.id == o)
                    .ok_or_else(|| Diagnostic::error("E210", "operator is not known yet").at(&at.span))?;
                let class = match (&b.rhs, &b.ty) {
                    (Rhs::Native(n), _) => n.class.clone(),
                    (_, Ty::Op(c)) => c.clone(),
                    _ => return self.fail("E210", "the class of this operator is not known at build time", at),
                };
                V::Lit(Lit::Str(match name {
                    "op-class" => class,
                    "op-family" => self.target.catalog.classes.get(&class).map_or(String::new(), |c| c.family.clone()),
                    _ => match &self.labels[&o] {
                        Label::Exact(p) => unescape(p.rsplit('/').next().unwrap_or(p).trim_start_matches("external:")),
                        Label::Role { .. } => return self.fail("E223", "this operator has no explicit id", at),
                    },
                }))
            }
            "class-family" | "class-params" => {
                let c = self.text(&v[0], &args[0])?;
                let Some(k) = self.target.catalog.classes.get(&c) else {
                    return self.fail("E301", format!("operator class `{c}` is not in the catalog"), at);
                };
                if name == "class-family" {
                    return Ok(V::Lit(Lit::Str(k.family.clone())));
                }
                let s = |x: &str| V::Lit(Lit::Str(x.to_string()));
                V::List(
                    k.params
                        .iter()
                        .map(|(n, p)| {
                            let menu = p.menu.iter().flat_map(|m| &m.values).map(|x| s(x)).collect();
                            V::Rec(
                                [
                                    ("name".to_string(), s(n)),
                                    ("type".into(), s(&p.ty)),
                                    ("page".into(), s(&p.page)),
                                    ("menu".into(), V::List(menu)),
                                ]
                                .into(),
                            )
                        })
                        .collect(),
                )
            }
            other => return self.fail("E201", format!("built-in `{other}` is not implemented"), at),
        })
    }

    fn resolve(&self, mut v: VId, mut out: u32) -> (VId, u32) {
        for _ in 0..=self.forwards.len() {
            match self.forwards.get(&v) {
                Some(V::Dyn(t)) => v = *t,
                Some(V::Port(t, o)) => (v, out) = (*t, *o),
                _ => break,
            }
        }
        (v, out)
    }

    fn output(&self, v: &V) -> Res<Out> {
        Ok(match v.peel() {
            V::Dyn(i) => Out::Atom(Atom::Val(*i)),
            V::Port(i, o) => Out::Port(PortRef { node: *i, out: *o }),
            V::Lit(l) => Out::Atom(Atom::Lit(l.clone(), None)),
            V::List(x) => Out::List(x.iter().map(|y| self.output(y)).collect::<Res<_>>()?),
            V::Ports(x) => Out::Ports(x.clone()),
            V::Rec(r) => Out::List(r.values().map(|y| self.output(y)).collect::<Res<_>>()?),
            V::Kw(k) => Out::Data(json!(k)),
            V::Qty(d, x) => Out::Data(json!({"unit": d.name(), "value": Lit::F32(*x).json()})),
            V::Ref(i) => Out::Port(PortRef { node: *i, out: 0 }),
            _ => return Err(Diagnostic::error("E210", "this value cannot be a patch output")),
        })
    }

    fn finish(mut self, patch: &Gid, outs: Vec<(String, V)>) -> Res<(Program, Vec<Diagnostic>)> {
        let mut outputs = vec![];
        for (k, v) in &outs {
            outputs.push((k.clone(), self.output(v)?));
        }
        // Names: qualify a role only when siblings share it or a collection key is involved.
        let mut count: HashMap<(String, String), usize> = HashMap::new();
        for l in self.labels.values() {
            if let Label::Role { base, role, .. } = l {
                *count.entry((base.clone(), role.clone())).or_default() += 1;
            }
        }
        let name = |l: &Label| match l {
            Label::Exact(p) => p.clone(),
            Label::Role { base, role, pos, keyed } => {
                if *keyed || count[&(base.clone(), role.clone())] > 1 {
                    format!("{base}/{role}@{pos}")
                } else {
                    format!("{base}/{role}")
                }
            }
        };
        let mut bindings = std::mem::take(&mut self.bindings);
        bindings.retain(|b| !matches!(b.rhs, Rhs::Forward));
        for b in &mut bindings {
            b.path = name(&self.labels[&b.id]);
            if let Rhs::Region { body, .. } = &mut b.rhs {
                body.iter_mut().for_each(|x| x.path = name(&self.labels[&x.id]));
            }
        }
        // Dense identifiers: index in the top-level list, region-local values after them.
        let index: HashMap<VId, VId> = bindings.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
        let mut p = Program {
            independent: std::mem::take(&mut self.independent),
            module: patch.module.clone(),
            patch: patch.name.text.clone(),
            bindings,
            states: std::mem::take(&mut self.states),
            outputs,
            externs: std::mem::take(&mut self.externs),
            steps: self.steps,
        };
        p.visit(&mut |_, s| match s {
            Slot::Atom(Atom::Val(v)) | Slot::Id(v) => *v = self.resolve(*v, 0).0,
            Slot::Port(p) => (p.node, p.out) = self.resolve(p.node, p.out),
            Slot::Atom(Atom::Lit(..)) => {}
        });
        p.renumber(&|v| index[&v]);
        let mut seen: HashMap<&str, &Binding> = HashMap::new();
        for b in &p.bindings {
            if let Some(a) = seen.insert(&b.path, b) {
                return Err(Diagnostic::error(
                    "E223",
                    format!("two values share the path `{}`; name them with `let` or iterate with a keyed `for`", b.path),
                )
                .at(&b.origin.span)
                .label(&a.origin.span, "first use")
                .path(&b.path));
            }
        }
        Ok((p, self.warnings))
    }
}
