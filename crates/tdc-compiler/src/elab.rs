//! Elaboration: evaluates static forms, instantiates functions and loops, and emits ANF.
//!
//! Identity rules (specification §11): an explicit `:id`/`:key` or the local binder names a value;
//! function calls and keyed loops add an instance prefix. Anonymous pure operations use a role
//! (`h/mul`); only when a role repeats under one binder is it qualified by its operand position.
//! Line numbers and iteration counts are never part of an identity.
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use tdc_ir::ir::*;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::expand::Budget;
use tdc_syntax::syntax::Origin;
use tdc_types::scalar::Lit;
use tdc_types::types::*;

mod component;
mod finish;
mod forms;

pub(crate) use component::Home;

#[derive(Clone, Debug)]
pub(crate) enum V {
    Lit(Lit),
    Kw(String),
    Qty(Dim, f32),
    List(Vec<V>),
    Rec(BTreeMap<String, V>),
    Dyn(VId),
    Port(VId, u32),
    Ref(VId),
    /// `(direct x)`. Only a parameter of an operator takes it.
    Direct(VId),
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

/// What is wrong with `(direct x)` elsewhere, and the way out.
const MISPLACED: (&str, &str) = ("`direct` stands only in a parameter of an operator", "name the operator with `(ref x)` here");

impl V {
    /// The value without the component that it comes from.
    pub(crate) fn plain(self) -> V {
        match self {
            V::Comp(_, v) => v.plain(),
            v => v,
        }
    }
    pub(crate) fn peel(&self) -> &V {
        match self {
            V::Comp(_, v) => v.peel(),
            v => v,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Closure {
    Lambda { env: Vec<V>, body: Rc<Expr> },
    Global(Gid),
}

/// Pending name of a binding, resolved once every sibling is known.
#[derive(Clone, Debug)]
pub(crate) enum Label {
    Exact(String),
    Role { base: String, role: String, pos: String, keyed: bool },
}

#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub(crate) prefix: String,
    pub(crate) binder: Option<String>,
}

pub(crate) struct Elab<'a> {
    pub(crate) unit: &'a Unit,
    pub(crate) target: &'a Target,
    budget: &'a Budget,
    pub(crate) steps: usize,
    pub(crate) bindings: Vec<Binding>,
    pub(crate) labels: HashMap<VId, Label>,
    states: Vec<StateCell>,
    reads: HashMap<usize, VId>,
    next_id: VId,
    pub(crate) scope: Scope,
    /// Operand position inside the current definition, with map keys.
    pos: Vec<String>,
    pub(crate) calls: Vec<Span>,
    duplicates: Vec<(String, u32)>,
    /// Path of the innermost `clone`. Copies of one argument in different clones are intentional.
    clone: String,
    owners: HashMap<String, u32>,
    used: HashMap<String, Span>,
    globals: HashMap<Gid, V>,
    forwards: HashMap<VId, V>,
    /// Operators of components, by path.
    pub(crate) homes: HashMap<String, VId>,
    /// Paths of all components so far, and whether they have options or controls.
    pub(crate) places: HashMap<String, bool>,
    pub(crate) in_region: bool,
    pub(crate) independent: std::collections::BTreeSet<String>,
    components: std::collections::BTreeMap<String, (Rc<Origin>, Vec<Span>)>,
    pub(crate) warnings: Vec<Diagnostic>,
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
        homes: HashMap::new(),
        places: HashMap::new(),
        in_region: false,
        independent: Default::default(),
        components: Default::default(),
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
    pub(crate) fn step(&mut self, at: &Rc<Origin>) -> Res<()> {
        self.steps += 1;
        if self.steps > self.budget.steps {
            return Err(Diagnostic::error("E121", format!("static evaluation exceeds {} steps", self.budget.steps)).at(&at.span));
        }
        Ok(())
    }

    pub(crate) fn fail<T>(&self, code: &str, m: impl Into<String>, at: &Rc<Origin>) -> Res<T> {
        let mut d = Diagnostic::error(code, m).at(&at.span).path(&self.base());
        d.macro_stack = at.stack.clone();
        for c in self.calls.iter().rev().take(4) {
            d = d.label(c, "instantiated here");
        }
        Err(d)
    }

    pub(crate) fn base(&self) -> String {
        match &self.scope.binder {
            Some(b) => format!("{}/{}", self.scope.prefix, escape(b)),
            None => self.scope.prefix.clone(),
        }
    }

    /// Name of a value that has its own identity: explicit id, direct binder, or role.
    pub(crate) fn named(&self, id: Option<&str>, role: &str) -> Label {
        match id {
            Some(id) => Label::Exact(below(&self.scope.prefix, id)),
            None if self.pos.is_empty() && self.scope.binder.is_some() => Label::Exact(self.base()),
            None => self.role(role),
        }
    }

    pub(crate) fn role(&self, role: &str) -> Label {
        Label::Role { base: self.base(), role: role.into(), pos: self.pos.join("."), keyed: self.pos.iter().any(|p| p.starts_with('[')) }
    }

    pub(crate) fn emit(&mut self, rhs: Rhs, ty: Ty, effects: Vec<String>, label: Label, at: &Rc<Origin>) -> Res<VId> {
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
    pub(crate) fn unique_effect(&mut self, what: &str, at: &Rc<Origin>) -> Res<()> {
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

    pub(crate) fn state(&mut self, cell: StateCell, at: &Rc<Origin>) -> Res<usize> {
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

    pub(crate) fn atom(&self, v: &V, e: &Expr) -> Res<Atom> {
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

    pub(crate) fn at<T>(&mut self, pos: impl Into<String>, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        self.pos.push(pos.into());
        let r = f(self);
        self.pos.pop();
        r
    }

    /// Evaluates operand `i` of the current form.
    pub(crate) fn arg(&mut self, i: usize, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        self.raw_arg(i, e, env).map(V::plain)
    }

    /// Like `arg`, for forms that pass a value on: a component stays recognizable.
    pub(crate) fn raw_arg(&mut self, i: usize, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        self.at(i.to_string(), |s| s.eval(e, env))
    }

    pub(crate) fn within<T>(&mut self, scope: Scope, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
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

    pub(crate) fn apply(&mut self, f: &V, args: Vec<V>, at: &Rc<Origin>) -> Res<V> {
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

    pub(crate) fn op_of(&self, v: &V, e: &Expr) -> Res<VId> {
        match v.peel() {
            V::Dyn(i) | V::Port(i, _) | V::Ref(i) => Ok(*i),
            V::Direct(_) => self.fail("E210", MISPLACED.0, &e.origin).map_err(|d: Box<Diagnostic>| d.fix(MISPLACED.1, None)),
            _ => self.fail("E210", "expected an operator", &e.origin),
        }
    }

    pub(crate) fn port(&self, v: &V, e: &Expr) -> Res<PortRef> {
        match v.peel() {
            V::Dyn(i) => Ok(PortRef { node: *i, out: 0 }),
            V::Port(i, o) => Ok(PortRef { node: *i, out: *o }),
            _ => self.fail("E320", "a wire needs an operator output", &e.origin),
        }
    }

    pub(crate) fn lit(&self, v: &V, e: &Expr) -> Res<Lit> {
        match v.peel() {
            V::Lit(l) => Ok(l.clone()),
            V::Kw(k) => Ok(Lit::Str(k.clone())),
            V::Qty(_, x) => Ok(Lit::F32(*x)),
            _ => self.fail("E221", "expected a value known at build time", &e.origin),
        }
    }

    pub(crate) fn text(&self, v: &V, e: &Expr) -> Res<String> {
        match self.lit(v, e)? {
            Lit::Str(s) => Ok(s),
            l => self.fail("E210", format!("expected a string, found {l}"), &e.origin),
        }
    }

    /// Text of an option that may be left out.
    pub(crate) fn text_at(&mut self, option: &str, x: Option<&Expr>, env: &mut Vec<V>) -> Res<Option<String>> {
        let Some(x) = x else { return Ok(None) };
        let v = self.at(option, |s| s.eval(x, env))?;
        self.text(&v, x).map(Some)
    }

    pub(crate) fn eval(&mut self, e: &Expr, env: &mut Vec<V>) -> Res<V> {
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
}
