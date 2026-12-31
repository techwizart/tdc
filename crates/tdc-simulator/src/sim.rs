//! Reference CPU semantics for the modeled subset. Demand-driven, one frame per tick.
//!
//! State is read from a snapshot taken at the start of the tick and committed together at its
//! end. Cells outside the demanded part of the graph keep their value. A TOP is modeled as one
//! uniform sample. Nothing here describes TouchDesigner's cook order.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tdc_ir::ir::*;
use tdc_ir::validate::{dependencies, validate};
use tdc_schema::resolve::Limit;
use tdc_schema::rules::{Choice, Model};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, err};
use tdc_types::scalar::{Lit, apply, lag_step};
use tdc_types::types::Ty;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Lit(Lit),
    /// Parameters of a modeled geometry node.
    Shape(BTreeMap<String, Lit>),
    Many(Vec<Lit>),
    Unsupported(String),
}

impl Val {
    pub fn json(&self) -> Value {
        match self {
            Val::Lit(l) => l.json(),
            Val::Shape(m) => json!(m.iter().map(|(k, v)| (k.clone(), v.json())).collect::<BTreeMap<_, _>>()),
            Val::Many(v) => json!(v.iter().map(Lit::json).collect::<Vec<_>>()),
            Val::Unsupported(m) => json!({"unsupported": m}),
        }
    }
    pub fn f32(&self) -> Option<f32> {
        if let Val::Lit(Lit::F32(x)) = self { Some(*x) } else { None }
    }
}

/// The slots of an operator up to its last wire. Models count wires from the first input on, so an empty slot between them is not modeled.
pub(crate) fn slots<W>(inputs: &[Option<W>]) -> impl Iterator<Item = Result<&W, Val>> {
    let filled = inputs.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
    inputs[..filled].iter().map(|w| w.as_ref().ok_or_else(|| Val::Unsupported("an empty input before a wire is not modeled".into())))
}

/// What the switches of components hold back, as beginnings of paths: nothing in a component that is bypassed, locked or stopped cooks as the models say. A switch without a
/// known value may be any of that.
pub(crate) fn held<'x>(switches: impl Iterator<Item = (&'x str, &'x str, Option<bool>)>) -> Vec<String> {
    let usual = |k: &str| match k.strip_prefix(tdc_ir::graph::FLAG) {
        Some("bypass" | "lock") => Some(false),
        Some("allowCooking") => Some(true),
        _ => None,
    };
    let holds = |x: &(&str, &str, Option<bool>)| tdc_ir::graph::is_component(x.0) && usual(x.1).is_some_and(|u| x.2 != Some(u));
    switches.filter(holds).map(|x| format!("{}/", x.0)).collect()
}

pub(crate) fn is_held(held: &[String], path: &str) -> Option<Val> {
    let c = held.iter().find(|h| path.starts_with(h.as_str()))?;
    Some(Val::Unsupported(format!("{} is bypassed, locked or stopped, and what stands in it is not modeled then", c.trim_end_matches('/'))))
}

/// A number that TouchDesigner moves into the range of the parameter. The models calculate with the number as it was written.
pub(crate) fn moved(t: &Target, class: &str, param: &str, x: &Lit) -> Option<Val> {
    let p = t.catalog.classes.get(class)?.params.get(param)?;
    let outside = p.limit(x.f64()?) != Limit::Inside;
    outside.then(|| Val::Unsupported(format!("{class}.{param} is outside of its range, which is not modeled")))
}

/// Scalar model of one native operator. The adapter file supplies the model and its parameter names. `prev` is what a delayed reference had one frame before. What follows from
/// an earlier frame is as unsupported as that frame.
pub fn class_model(
    class: &str,
    model: Option<&Model>,
    inputs: &[Val],
    par: &BTreeMap<String, Lit>,
    prev: &Val,
    dt: f64,
    memory: &mut Val,
) -> Val {
    let v = one_frame(class, model, inputs, par, prev, dt, memory);
    if matches!((model, &v), (Some(Model::Lag { .. }), Val::Unsupported(_))) {
        *memory = v.clone();
    }
    v
}

fn one_frame(
    class: &str,
    model: Option<&Model>,
    inputs: &[Val],
    par: &BTreeMap<String, Lit>,
    prev: &Val,
    dt: f64,
    memory: &mut Val,
) -> Val {
    let no = |m: String| Val::Unsupported(m);
    let mut xs = vec![];
    for i in inputs {
        match i {
            Val::Lit(Lit::F32(x)) => xs.push(*x),
            Val::Unsupported(m) => return no(m.clone()),
            other => return no(format!("{class} input {other:?} is not a scalar sample")),
        }
    }
    // Switches are no parameters of the model. Bypass passes the first input on, a lock keeps data that nobody knows here, and the others
    // change no result.
    let on = |k: &str| par.get(&format!("{}{k}", tdc_ir::graph::FLAG)) == Some(&Lit::Bool(true));
    if on("lock") {
        return no(format!("the data that a locked {class} keeps is not known"));
    }
    if on("bypass") {
        return xs.first().map_or_else(|| no(format!("a bypassed {class} without an input is not modeled")), |x| Val::Lit(Lit::F32(*x)));
    }
    let par = &par.iter().filter(|p| !tdc_ir::graph::is_state(p.0)).map(|(k, v)| (k.clone(), v.clone())).collect::<BTreeMap<_, _>>();
    let Some(model) = model else { return no(format!("{class} has no modeled semantics")) };
    if let Some(known) = model.params()
        && let Some(k) = par.keys().find(|k| !known.contains(&k.as_str()))
    {
        return no(format!("the effect of {class}.{k} is not modeled"));
    }
    let given = |k: &str| par.get(k).and_then(Lit::f64).map(|x| x as f32);
    let word = |k: &str| if let Some(Lit::Str(s)) = par.get(k) { Some(s.as_str()) } else { None };
    // Defaults of the catalog are unknown, so a missing value has no meaning.
    let num = |k: &str| given(k).ok_or_else(|| no(format!("{class}.{k} has an unknown default")));
    let f = |x: f32| Val::Lit(Lit::F32(x));
    let mut result = || -> Result<Val, Val> {
        Ok(match (model, xs.as_slice()) {
            (Model::Record, []) => Val::Shape(par.clone()),
            (Model::Delay { .. }, _) => prev.clone(),
            (Model::Constant { value }, []) => f(num(value)?),
            (Model::Identity, [x]) => f(*x),
            (Model::Blend { amount }, [a, b]) => {
                let k = num(amount)?;
                f(a * (1.0 - k) + b * k)
            }
            (Model::Clamp { when, low, high }, [x]) if when.iter().all(|(k, v)| word(k) == Some(v)) => {
                apply("clamp", &[Lit::F32(*x), Lit::F32(num(low)?), Lit::F32(num(high)?)]).map_or_else(no, Val::Lit)
            }
            (Model::Lag { attack, release }, [x]) => {
                let Some(y) = memory.f32() else { return Err(memory.clone()) };
                *memory = f(lag_step(*x, y, num(attack)?, num(release)?, dt));
                memory.clone()
            }
            (Model::Combine { pre, fold, gain, offset, .. }, [_, ..]) => {
                let chosen = |c: &Option<Choice>| -> Result<Option<String>, Val> {
                    let Some(c) = c else { return Ok(None) };
                    let Some(w) = word(&c.param) else {
                        return if c.required { Err(no(format!("{class}.{} has an unknown default", c.param))) } else { Ok(None) };
                    };
                    c.values.get(w).cloned().map(Some).ok_or_else(|| no(format!("{class}.{}={w} is not modeled", c.param)))
                };
                let unary = chosen(pre)?;
                let ys = xs.iter().map(|x| match unary.as_deref() {
                    Some("negate") => -x,
                    Some("absolute") => x.abs(),
                    _ => *x,
                });
                let ys: Vec<f32> = ys.collect();
                let op = chosen(fold)?;
                if op.is_none() && ys.len() > 1 {
                    return Err(no(format!("the way {class} joins {} inputs is not known", ys.len())));
                }
                let mut acc = ys[0];
                for y in &ys[1..] {
                    let op = op.as_deref().unwrap_or_default();
                    let Ok(Lit::F32(r)) = apply(op, &[Lit::F32(acc), Lit::F32(*y)]) else {
                        return Err(no(format!("{class} cannot apply `{op}`")));
                    };
                    acc = r;
                }
                // One step alone gives the same result in either precision. Two steps do not.
                let mut wide = f64::from(acc);
                if let Some(g) = gain.as_deref().and_then(given) {
                    wide *= f64::from(g);
                }
                if let Some(o) = offset.as_deref().and_then(given) {
                    wide += f64::from(o);
                }
                f(wide as f32)
            }
            _ => no(format!("this configuration of {class} is not modeled")),
        })
    };
    result().unwrap_or_else(|e| e)
}

/// How much of a program the model can evaluate, measured by running two ticks with neutral inputs: what a value had one frame before shows only in the second. An operator that
/// no output needs is not evaluated, so with one of them it is not all.
pub fn coverage(p: &Program, t: &Target) -> &'static str {
    let neutral = |ty: &Ty| match ty {
        Ty::Bool => Lit::Bool(false),
        Ty::Int => Lit::Int(0),
        Ty::F64 => Lit::F64(0.0),
        Ty::Str => Lit::Str(String::new()),
        _ => Lit::F32(0.0),
    };
    let inputs = p.bindings.iter().filter_map(|b| match (&b.rhs, &b.ty) {
        (Rhs::Input(n), Ty::Sig(s, _)) => Some((n.clone(), neutral(s))),
        (Rhs::Input(n) | Rhs::External(n), ty) => Some((n.clone(), neutral(ty))),
        _ => None,
    });
    let inputs = inputs.collect();
    let frame = Sim::new(p, t).and_then(|mut s| s.step(&inputs, None, 1.0 / 60.0).and_then(|_| s.step(&inputs, None, 1.0 / 60.0)));
    // A value without a model counts also where a delay keeps it from the outputs for now, however long.
    let known = |f: &Frame, b: &Binding| match f.values.get(&b.path) {
        Some(v) => !matches!(v, Val::Unsupported(_)),
        None => !matches!(b.rhs, Rhs::Native(_)),
    };
    let all = |f: &Frame| p.bindings.iter().filter(|b| !tdc_ir::graph::is_component(&b.path)).all(|b| known(f, b));
    match frame {
        Ok(f) if f.unsupported.is_empty() && all(&f) => "modeled",
        Ok(f) if f.unsupported.is_empty() && !f.outputs.is_empty() => "partial",
        Ok(f) if f.unsupported.len() < f.outputs.len() => "partial",
        _ => "unsupported",
    }
}

/// What a state has before the first frame.
pub(crate) const START: Val = Val::Lit(Lit::F32(0.0));

fn delay_source(m: Option<&Model>) -> Option<&str> {
    if let Some(Model::Delay { source }) = m { Some(source) } else { None }
}

/// One exported state cell. The kind decides whether a later program may take the value over.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub kind: String,
    pub value: Val,
}

pub struct Sim<'a> {
    p: &'a Program,
    t: &'a Target,
    order: Vec<usize>,
    pub state: Vec<Option<Val>>,
    /// Memory of modeled native operators, by binding.
    memory: HashMap<usize, Val>,
    last: HashMap<usize, Val>,
    held: Vec<String>,
    pub tick: u64,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub tick: u64,
    pub values: BTreeMap<String, Val>,
    pub outputs: Vec<(String, Val)>,
    pub unsupported: Vec<String>,
    pub approximated: Vec<String>,
}

impl Frame {
    pub fn json(&self) -> Value {
        json!({
            "tick": self.tick,
            "outputs": self.outputs.iter().map(|(k, v)| (k.clone(), v.json())).collect::<BTreeMap<_, _>>(),
            "unsupported": self.unsupported, "approximated": self.approximated,
        })
    }
    pub fn output(&self, k: &str) -> Option<&Val> {
        self.outputs.iter().find(|o| o.0 == k).map(|o| &o.1)
    }
}

impl<'a> Sim<'a> {
    pub fn new(p: &'a Program, t: &'a Target) -> Res<Sim<'a>> {
        let ranks = validate(p, t, false)?.ranks;
        let mut order: Vec<usize> = (0..p.bindings.len()).collect();
        order.sort_by_key(|i| (ranks[*i], *i));
        let native = p.bindings.iter().filter_map(|b| if let Rhs::Native(n) = &b.rhs { Some((b.path.as_str(), n)) } else { None });
        let held = held(native.flat_map(|(at, n)| {
            n.params.iter().map(move |(k, v, _)| {
                let on = if let PVal::Set(Atom::Lit(Lit::Bool(x), _)) = v { Some(*x) } else { None };
                (at, k.as_str(), on)
            })
        }));
        Ok(Sim { p, t, order, state: vec![None; p.states.len()], memory: HashMap::new(), last: HashMap::new(), held, tick: 0 })
    }

    /// Uses another evaluation order. It must respect the rank certificate.
    pub fn permute(&mut self, key: impl Fn(usize) -> u64) -> Res<()> {
        let ranks = validate(self.p, self.t, false)?.ranks;
        self.order.sort_by_key(|i| (ranks[*i], key(*i)));
        Ok(())
    }

    pub fn reset(&mut self) {
        self.state.iter_mut().for_each(|s| *s = None);
        self.memory.clear();
        self.last.clear();
        self.tick = 0;
    }

    /// Every cell of the program with its identity and kind. `Err` holds the binding of a native memory.
    fn cells(&self) -> Vec<(String, String, Result<usize, usize>)> {
        let explicit = self
            .p
            .states
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), format!("{} {}", if c.implicit { "lag" } else { "state" }, c.ty), Ok(i)));
        let native = self.p.bindings.iter().filter_map(|b| match &b.rhs {
            Rhs::Native(n) if self.model(&n.class).is_some_and(Model::has_memory) => {
                Some((format!("op:{}", b.path), format!("td/{}", n.class), Err(b.id)))
            }
            _ => None,
        });
        explicit.chain(native).collect()
    }

    fn model(&self, class: &str) -> Option<&'a Model> {
        self.t.adapters.classes.get(class)?.model.as_ref()
    }

    fn native_memory(&mut self, i: usize) -> &mut HashMap<usize, Val> {
        let delay = matches!(&self.p.bindings[i].rhs, Rhs::Native(n) if delay_source(self.model(&n.class)).is_some());
        if delay { &mut self.last } else { &mut self.memory }
    }

    /// State by StateId, for a reload after an edit. Cells without a value are left out.
    pub fn export(&mut self) -> BTreeMap<String, Saved> {
        let mut out = BTreeMap::new();
        for (id, kind, at) in self.cells() {
            let value = match at {
                Ok(i) => self.state[i].clone(),
                Err(i) => self.native_memory(i).get(&i).cloned(),
            };
            value.map(|value| out.insert(id, Saved { kind, value }));
        }
        out
    }

    /// Restores saved state. A cell that changed its kind or type refuses the whole import. New cells start from their initializer.
    pub fn import(&mut self, saved: &BTreeMap<String, Saved>) -> Res<()> {
        let cells = self.cells();
        for (id, kind, _) in &cells {
            if let Some(s) = saved.get(id).filter(|s| s.kind != *kind) {
                return Err(Diagnostic::error(
                    "E730",
                    format!("state `{id}` was `{}` and is now `{kind}`; it must be reset or migrated", s.kind),
                )
                .path(id)
                .types(kind, &s.kind));
            }
        }
        self.reset();
        for (id, _, at) in cells {
            let Some(s) = saved.get(&id) else { continue };
            match at {
                Ok(i) => self.state[i] = Some(s.value.clone()),
                Err(i) => drop(self.native_memory(i).insert(i, s.value.clone())),
            }
        }
        Ok(())
    }

    fn roots(o: &Out, out: &mut Vec<usize>) {
        match o {
            Out::Atom(Atom::Val(v)) => out.push(*v),
            Out::Port(p) => out.push(p.node),
            Out::List(v) => v.iter().for_each(|x| Self::roots(x, out)),
            Out::Ports(v) => out.extend(v),
            _ => {}
        }
    }

    /// Bindings needed this tick, following state updates of demanded cells.
    fn demanded(&self, outputs: Option<&[&str]>) -> BTreeSet<usize> {
        let mut stack = vec![];
        for (k, o) in &self.p.outputs {
            if outputs.is_none_or(|d| d.contains(&k.as_str())) {
                Self::roots(o, &mut stack);
            }
        }
        let deps = dependencies(self.p, self.t);
        let mut into: HashMap<usize, Vec<usize>> = HashMap::new();
        deps.iter().for_each(|d| into.entry(d.to).or_default().push(d.from));
        let mut seen = BTreeSet::new();
        while let Some(v) = stack.pop() {
            if seen.insert(v) {
                stack.extend(into.get(&v).into_iter().flatten());
            }
        }
        seen
    }

    /// Advances one tick. `demand` limits evaluation to some outputs; `dt` is in seconds.
    pub fn step(&mut self, inputs: &BTreeMap<String, Lit>, demand: Option<&[&str]>, dt: f64) -> Res<Frame> {
        if !(dt.is_finite() && dt >= 0.0) {
            return err("E461", "the tick length must be finite and non-negative");
        }
        let live = self.demanded(demand);
        let mut env: HashMap<usize, Val> = HashMap::new();
        let mut next: Vec<(usize, Val)> = vec![];
        let mut approximated = BTreeSet::new();
        for i in self.order.clone() {
            if !live.contains(&i) {
                continue;
            }
            let b = &self.p.bindings[i];
            if matches!(b.ty, Ty::Fam(_) | Ty::Op(_)) && !matches!(b.rhs, Rhs::External(_)) {
                approximated.insert(format!("{}: native outputs are modeled as one sample", b.path));
            }
            let v = match &b.rhs {
                Rhs::Input(n) | Rhs::External(n) => match inputs.get(n) {
                    Some(l) => Val::Lit(l.clone()),
                    None => Val::Unsupported(format!("no value was supplied for input `{n}`")),
                },
                Rhs::Const(l) => Val::Lit(l.clone()),
                Rhs::Prim(op, a) => self.prim(op, a, &env),
                Rhs::Lag { state, input, attack, release } => match atom(input, &env) {
                    Val::Lit(Lit::F32(x)) => {
                        let r = match self.state[*state].clone().unwrap_or(START) {
                            Val::Lit(Lit::F32(y)) => Val::Lit(Lit::F32(lag_step(x, y, *attack, *release, dt))),
                            v => unsupported(v),
                        };
                        next.push((*state, r.clone()));
                        r
                    }
                    v => {
                        let r = unsupported(v);
                        next.push((*state, r.clone()));
                        r
                    }
                },
                Rhs::ReadPrev(s) => match &self.state[*s] {
                    Some(v) => v.clone(),
                    None => atom(&self.p.states[*s].init, &env),
                },
                Rhs::Native(n) => {
                    let ins: Vec<Val> = slots(&n.inputs)
                        .map(|p| {
                            let p = match p {
                                Ok(p) => p,
                                Err(gap) => return gap,
                            };
                            match env.get(&p.node) {
                                _ if p.out > 0 => Val::Unsupported("secondary outputs are not modeled".into()),
                                Some(v) => v.clone(),
                                // Only a wire that brings the last frame leads to a value that is not there yet.
                                None => Val::Unsupported("a loop of wires is not modeled".into()),
                            }
                        })
                        .collect();
                    let mut par = BTreeMap::new();
                    let mut bad = None;
                    for (k, v, _) in &n.params {
                        match v {
                            PVal::Set(a) => match atom(a, &env) {
                                Val::Lit(l) => {
                                    bad = bad.or_else(|| moved(self.t, &n.class, k, &l));
                                    par.insert(k.clone(), l);
                                }
                                v => bad = Some(unsupported(v)),
                            },
                            v if v.named().is_some() && delay_source(self.model(&n.class)) == Some(k) => {}
                            _ => bad = Some(Val::Unsupported(format!("{}.{k} is not a modeled value", n.class))),
                        }
                    }
                    if let Some(k) = delay_source(self.model(&n.class))
                        && !n.params.iter().any(|x| x.0 == k && x.1.named().is_some())
                    {
                        bad = Some(Val::Unsupported(format!("{}.{k} names no operator", n.class)));
                    }
                    let prev = self.last.get(&i).cloned().unwrap_or(START);
                    let mut m = self.memory.get(&i).cloned().unwrap_or(START);
                    let v = bad.unwrap_or_else(|| class_model(&n.class, self.model(&n.class), &ins, &par, &prev, dt, &mut m));
                    self.memory.insert(i, m);
                    v
                }
                Rhs::Region { max, init, params, body, cond, yields } => self.region(*max, init, params, body, cond.as_ref(), yields, &env),
                Rhs::Project(v, k) => match &env[v] {
                    Val::Many(r) => Val::Lit(r[*k].clone()),
                    v => unsupported(v.clone()),
                },
                Rhs::Argument | Rhs::Forward => Val::Unsupported("internal placeholder".into()),
            };
            let v = is_held(&self.held, &b.path).unwrap_or(v);
            env.insert(i, v);
        }
        for i in &live {
            if let Rhs::ReadPrev(s) = self.p.bindings[*i].rhs
                && let Some(a) = &self.p.states[s].next
            {
                next.push((s, atom(a, &env)));
            }
        }
        // Simultaneous commit.
        for (s, v) in next {
            self.state[s] = Some(v);
        }
        for i in &live {
            if let Rhs::Native(n) = &self.p.bindings[*i].rhs
                && let Some(t) = n.params.iter().find(|x| delay_source(self.model(&n.class)) == Some(&x.0)).and_then(|x| x.1.named())
            {
                self.last.insert(*i, env.get(&t).cloned().unwrap_or_else(|| Val::Unsupported("value was not demanded".into())));
            }
        }
        self.tick += 1;
        let mut outputs = vec![];
        for (k, o) in &self.p.outputs {
            if demand.is_none_or(|d| d.contains(&k.as_str())) {
                flatten(k, o, self.p, &env, &mut outputs);
            }
        }
        let unsupported =
            outputs.iter().filter_map(|(k, v)| if let Val::Unsupported(m) = v { Some(format!("{k}: {m}")) } else { None }).collect();
        let values = env.into_iter().map(|(i, v)| (self.p.bindings[i].path.clone(), v)).collect();
        Ok(Frame { tick: self.tick, values, outputs, unsupported, approximated: approximated.into_iter().collect() })
    }

    fn prim(&self, op: &str, a: &[Atom], env: &HashMap<usize, Val>) -> Val {
        let mut v = vec![];
        for x in a {
            match atom(x, env) {
                Val::Lit(l) => v.push(l),
                other => return unsupported(other),
            }
        }
        match (op, v.as_slice()) {
            ("cross", [Lit::F32(a), Lit::F32(b), Lit::F32(k)]) => Val::Lit(Lit::F32(a * (1.0 - k) + b * k)),
            ("black-like", [_]) => Val::Lit(Lit::F32(0.0)),
            ("resample-hold" | "resample-last", [x]) => Val::Lit(x.clone()),
            ("channel", [x @ Lit::F32(_), Lit::Int(0)]) => Val::Lit(x.clone()),
            (o, _) if o.starts_with("reduce") || o.starts_with("resample") || o == "channel" => {
                Val::Unsupported(format!("`{o}` needs a multi-sample model"))
            }
            _ => apply(op, &v).map_or_else(Val::Unsupported, Val::Lit),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn region(
        &self,
        max: u32,
        init: &[Atom],
        params: &[VId],
        body: &[Binding],
        cond: Option<&Atom>,
        yields: &[Atom],
        outer: &HashMap<usize, Val>,
    ) -> Val {
        let mut carry: Vec<Val> = init.iter().map(|a| atom(a, outer)).collect();
        let mut env = outer.clone();
        for _ in 0..max {
            params.iter().zip(&carry).for_each(|(p, v)| {
                env.insert(*p, v.clone());
            });
            for b in body {
                if let Rhs::Prim(op, a) = &b.rhs {
                    let v = self.prim(op, a, &env);
                    env.insert(b.id, v);
                }
            }
            match cond.map(|c| atom(c, &env)) {
                None | Some(Val::Lit(Lit::Bool(true))) => carry = yields.iter().map(|y| atom(y, &env)).collect(),
                Some(Val::Lit(Lit::Bool(false))) => break,
                Some(v) => return unsupported(v),
            }
        }
        let r: Option<Vec<Lit>> = carry.iter().map(|v| if let Val::Lit(l) = v { Some(l.clone()) } else { None }).collect();
        r.map_or_else(|| Val::Unsupported("a loop value is not supported".into()), Val::Many)
    }
}

fn unsupported(v: Val) -> Val {
    match v {
        Val::Unsupported(m) => Val::Unsupported(m),
        other => Val::Unsupported(format!("{other:?} is not a scalar")),
    }
}

fn atom(a: &Atom, env: &HashMap<usize, Val>) -> Val {
    match a {
        Atom::Lit(l, _) => Val::Lit(l.clone()),
        Atom::Val(v) => env.get(v).cloned().unwrap_or_else(|| Val::Unsupported("value was not demanded".into())),
    }
}

fn flatten(k: &str, o: &Out, p: &Program, env: &HashMap<usize, Val>, out: &mut Vec<(String, Val)>) {
    match o {
        Out::Atom(a) => out.push((k.into(), atom(a, env))),
        Out::Port(r) if r.out == 0 => out.push((k.into(), atom(&Atom::Val(r.node), env))),
        Out::Port(_) => out.push((k.into(), Val::Unsupported("secondary outputs are not modeled".into()))),
        Out::List(v) => v.iter().enumerate().for_each(|(i, x)| flatten(&format!("{k}.{i}"), x, p, env, out)),
        Out::Ports(v) => v.iter().for_each(|x| out.push((format!("{k}:{}", p.path(*x)), atom(&Atom::Val(*x), env)))),
        Out::Data(_) => {}
    }
}
