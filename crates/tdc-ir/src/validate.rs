//! Whole-program checks on the logical IR: instantaneous acyclicity and effect ordering.
mod provides;
mod settings;

pub use settings::settings;

use crate::graph::is_component;
use crate::ir::*;
use crate::kernel::rank::{Dep, accept_temporal};
use std::collections::BTreeSet;
use tdc_schema::schema::{Contract, Takes, Target};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::{PyAst, Ty};

/// Result of validation, kept with the build.
#[derive(Clone, Debug, Default)]
pub struct Certificate {
    /// Rank of every binding; an evaluation order for one tick.
    pub ranks: Vec<u64>,
    /// Properties that could not be proven from the catalog and adapters.
    pub unresolved: Vec<String>,
}

impl Certificate {
    /// Strict mode refuses a program with unknown facts and names the first one.
    pub fn require_resolved(&self) -> Res<()> {
        match self.unresolved.first() {
            Some(first) => Err(Diagnostic::error("W312", format!("strict mode: {first}"))),
            None => Ok(()),
        }
    }
}

fn atoms(out: &mut Vec<Dep>, to: usize, a: &[Atom]) {
    for x in a {
        if let Atom::Val(v) = x {
            out.push(Dep { from: *v, to, delayed: false });
        }
    }
}

/// What the value of a parameter reads.
fn drives(add: &mut impl FnMut(VId, bool), v: &PVal, late: bool) {
    match v {
        PVal::Set(Atom::Val(v)) => add(*v, false),
        PVal::Ref(v) => add(*v, late),
        PVal::Refs(v) => v.iter().for_each(|v| add(*v, late)),
        PVal::Bind { target, .. } => add(*target, false),
        PVal::TdExpr { reads, .. } => reads.iter().for_each(|r| add(r.1, false)),
        PVal::PyExpr { reads, .. } => reads.iter().for_each(|r| add(r.0, false)),
        _ => {}
    }
}

/// Parameters of `me` that an expression on one of its other parameters reads.
fn own_parameters<'b>(reads: &[(String, VId)], body: &'b PyAst, me: VId, out: &mut Vec<&'b str>) {
    match body {
        PyAst::Param(k, p) if reads.iter().any(|r| r.0 == *k && r.1 == me) => out.push(p),
        PyAst::Bin(_, a, b) => {
            own_parameters(reads, a, me, out);
            own_parameters(reads, b, me, out);
        }
        PyAst::Neg(a) => own_parameters(reads, a, me, out),
        PyAst::Call(_, v) => v.iter().for_each(|x| own_parameters(reads, x, me, out)),
        _ => {}
    }
}

/// Whether an expression reads only parameters of a component that nothing in the program drives, such as its controls. They do not change
/// within a frame, so the reader does not wait for the component. Without this a component could not use an operator that follows its control.
fn reads_only_settings(p: &Program, from: VId, v: &PVal) -> bool {
    let (PVal::TdExpr { reads, body }, Some(b)) = (v, p.bindings.get(from)) else { return false };
    let Rhs::Native(x) = &b.rhs else { return false };
    let mut read = vec![];
    own_parameters(reads, body, from, &mut read);
    is_component(&b.path)
        && !read.is_empty()
        && x.params.iter().all(|(k, v, _)| matches!(v, PVal::Set(Atom::Lit(..))) || !read.contains(&k.as_str()))
}

/// Parameters of a component may follow its other parameters, such as its controls, as long as they do not go in a circle.
fn component_parameters(p: &Program) -> Res<()> {
    for b in p.bindings.iter().filter(|b| is_component(&b.path)) {
        let Rhs::Native(x) = &b.rhs else { continue };
        let mut deps = vec![];
        let at = |k: &str| x.params.iter().position(|p| p.0 == k);
        for (to, (_, v, _)) in x.params.iter().enumerate() {
            let mut read = vec![];
            if let PVal::TdExpr { reads, body } = v {
                own_parameters(reads, body, b.id, &mut read);
            }
            deps.extend(read.into_iter().filter_map(at).map(|from| Dep { from, to, delayed: false }));
        }
        if let Some(path) = find_cycle(x.params.len(), &deps) {
            let names: Vec<&str> = path.iter().map(|i| x.params[*i].0.as_str()).collect();
            let m = format!("parameters of the component depend on themselves: {}", names.join(" -> "));
            return Err(Diagnostic::error("E410", m).at(&x.params[path[0]].2.span).path(&b.path));
        }
    }
    Ok(())
}

/// What a native operator reads through its wires and parameters.
fn native_reads(p: &Program, t: &Target, b: &Binding, x: &Native, add: &mut impl FnMut(VId, bool)) {
    let late = t.delays_wires(&x.class);
    x.inputs.iter().flatten().for_each(|i| add(i.node, late));
    x.after.iter().for_each(|v| add(*v, false));
    for (k, v, _) in &x.params {
        // What a component reads of itself is checked by parameter.
        let mut own = |from: VId, late: bool| {
            let itself = from == b.id && is_component(&b.path) && matches!(v, PVal::TdExpr { .. });
            if !itself && !reads_only_settings(p, from, v) {
                add(from, late);
            }
        };
        drives(&mut own, v, t.delays(&x.class, k));
    }
}

/// Every dependency of the program. Only certified time crossings are marked as delayed.
pub fn dependencies(p: &Program, t: &Target) -> Vec<Dep> {
    let mut d = vec![];
    let n = p.bindings.len();
    for b in &p.bindings {
        let mut add = |from: VId, delayed: bool| d.push(Dep { from, to: b.id, delayed });
        match &b.rhs {
            Rhs::Prim(_, a) => atoms(&mut d, b.id, a),
            Rhs::Lag { input, .. } => atoms(&mut d, b.id, std::slice::from_ref(input)),
            Rhs::ReadPrev(s) => {
                let c = &p.states[*s];
                // The initial value is read on the first tick; the update belongs to the next one.
                if let Atom::Val(v) = c.init {
                    add(v, false);
                }
                if let Some(Atom::Val(v)) = c.next {
                    add(v, true);
                }
            }
            Rhs::Native(x) => native_reads(p, t, b, x, &mut add),
            Rhs::Foreign { inputs, uniforms, .. } => {
                inputs.iter().for_each(|i| add(i.node, false));
                uniforms.iter().flat_map(|u| &u.1).for_each(|v| drives(&mut add, v, false));
            }
            Rhs::Region { init, body, cond, yields, .. } => {
                let mut inner = vec![];
                atoms(&mut inner, b.id, init);
                cond.iter().for_each(|c| atoms(&mut inner, b.id, std::slice::from_ref(c)));
                atoms(&mut inner, b.id, yields);
                for x in body {
                    if let Rhs::Prim(_, a) = &x.rhs {
                        atoms(&mut inner, b.id, a);
                    }
                }
                // Region-local values are not nodes of the outer graph.
                d.extend(inner.into_iter().filter(|x| x.from < n));
            }
            Rhs::Project(v, _) => add(*v, false),
            Rhs::Input(_) | Rhs::External(_) | Rhs::Const(_) | Rhs::Argument | Rhs::Forward => {}
        }
    }
    d
}

/// Shortest instantaneous cycle, for the diagnostic.
pub fn find_cycle(n: usize, deps: &[Dep]) -> Option<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![vec![]; n];
    for d in deps.iter().filter(|d| !d.delayed && d.from < n && d.to < n) {
        out[d.from].push(d.to);
    }
    // The first of several that are equally short.
    (0..n).filter_map(|start| cycle_from(&out, start)).min_by_key(Vec::len)
}

/// Shortest way from a value back to itself. `out` lists what reads each value.
fn cycle_from(out: &[Vec<usize>], start: usize) -> Option<Vec<usize>> {
    let mut prev = vec![usize::MAX; out.len()];
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(a) = queue.pop_front() {
        for &b in &out[a] {
            if b == start {
                let back = std::iter::successors(Some(a), |x| (*x != start).then(|| prev[*x]));
                let mut path: Vec<usize> = std::iter::once(start).chain(back).collect();
                path.reverse();
                return Some(path);
            }
            if prev[b] == usize::MAX {
                prev[b] = a;
                queue.push_back(b);
            }
        }
    }
    None
}

pub fn validate(p: &Program, t: &Target, strict: bool) -> Res<Certificate> {
    let deps = dependencies(p, t);
    let Some(ranks) = accept_temporal(p.bindings.len(), &deps) else { return Err(cycle_error(p, &deps)) };
    component_parameters(p)?;
    effects(p, &deps)?;
    let mut unresolved = BTreeSet::from_iter(t.gaps());
    for b in &p.bindings {
        unknown_facts(p, t, b, &mut unresolved);
        if let Some(d) = host_ports(p, t, b).filter(Diagnostic::is_error) {
            return Err(Box::new(d));
        }
        // A component of the program gets its connectors from what stands in it.
        if let Rhs::Native(x) = &b.rhs
            && let Some(c) = t.adapters.classes.get(&x.class).filter(|_| !is_component(&b.path))
        {
            contract_ports(b, x, c)?;
            wire_families(p, t, b, x, c)?;
        }
    }
    let c = Certificate { ranks, unresolved: unresolved.into_iter().collect() };
    if strict {
        c.require_resolved()?;
    }
    Ok(c)
}

fn cycle_error(p: &Program, deps: &[Dep]) -> Box<Diagnostic> {
    let path = find_cycle(p.bindings.len(), deps).unwrap_or_default();
    let names: Vec<String> = path.iter().map(|v| p.path(*v)).collect();
    let mut d = Diagnostic::error("E410", format!("values depend on themselves within one tick: {}", names.join(" -> ")));
    for v in path.iter().skip(1) {
        let o = &p.bindings[*v].origin;
        d = if d.primary.is_none() { d.at(&o.span) } else { d.label(&o.span, "on the cycle") };
    }
    d.fix("carry the value across frames with `state`/`prev`/`next`", None)
}

/// What the catalog and the adapters do not tell about a value.
fn unknown_facts(p: &Program, t: &Target, b: &Binding, out: &mut BTreeSet<String>) {
    match &b.rhs {
        Rhs::Foreign { .. } if b.effects.iter().any(|e| e == "Unknown") => {
            out.insert(format!("{}: the state and dependencies of foreign code are not declared", b.path));
        }
        Rhs::External(name) if !p.independent.contains(name) => {
            out.insert(format!(
                "{}: the inputs of external operator {name:?} are not known, so a cycle through it cannot be excluded",
                b.path
            ));
        }
        Rhs::Native(x) => {
            for (k, ..) in x.params.iter().filter(|q| matches!(&q.1, PVal::PyExpr { reads, .. } if reads.is_empty())) {
                out.insert(format!("{}: the expression on `{k}` declares no `:reads`, so a cycle through it cannot be excluded", b.path));
            }
            for (k, ..) in x.params.iter().filter(|q| matches!(q.1, PVal::Opaque { .. })) {
                out.insert(format!("{}: the opaque value of `{k}` is not interpreted, so nobody knows what it reads", b.path));
            }
            if !t.adapters.classes.contains_key(&x.class) {
                // Where a running TouchDesigner of this build was asked for the number of inputs, only the rest is open.
                let ports = if t.takes(&x.class).is_some_and(|k| k.elsewhere.is_none()) { "" } else { "ports, " };
                out.insert(format!("{}: {ports}effects and state of {} are unknown", b.path, x.class));
            }
        }
        _ => {}
    }
}

/// Numbers of wires that another build or platform would not take. Nobody asked the one of the program, so they are only warnings.
pub fn doubtful_ports(p: &Program, t: &Target) -> Vec<Diagnostic> {
    p.bindings.iter().filter_map(|b| host_ports(p, t, b)).filter(|d| !d.is_error()).collect()
}

/// The number of wires that the host itself takes: an error where this build and platform said so, a warning where others did.
fn host_ports(p: &Program, t: &Target, b: &Binding) -> Option<Diagnostic> {
    let wires = match &b.rhs {
        Rhs::Native(x) => Some((x.class.as_str(), x.inputs.len(), x.inputs.iter().flatten().count())),
        Rhs::Foreign { contract, inputs, .. } => p.externs.get(contract).map(|e| (e.operator.as_str(), inputs.len(), inputs.len())),
        _ => None,
    };
    // A component has the connectors that the program gives it.
    let (class, slots, filled) = wires.filter(|_| !is_component(&b.path))?;
    let Takes { least, most, evidence, elsewhere } = t.takes(class)?;
    let (m, want, found) = if filled < least {
        (format!("{class} needs at least {least} wire(s), found {filled}"), least, filled)
    } else if slots > most {
        (format!("{class} accepts at most {most} wires, found {slots}"), most, slots)
    } else {
        return None;
    };
    let d = match elsewhere {
        None => Diagnostic::error("E320", m),
        Some(other) => Diagnostic::warning("W312", format!("{m}; that is known for {other}, not for {}", t.catalog.target())),
    };
    Some(*d.at(&b.origin.span).path(&b.path).types(want, found).contract(evidence))
}

/// The number of wires in the contract of the class.
fn contract_ports(b: &Binding, x: &Native, c: &Contract) -> Res<()> {
    let wires = x.inputs.len();
    let (m, want) = match c.max_inputs {
        Some(most) if wires > most as usize => (format!("{} accepts at most {most} wires, found {wires}", x.class), most),
        _ if x.inputs.iter().flatten().count() < c.min_inputs as usize => {
            (format!("{} needs at least {} wire(s)", x.class, c.min_inputs), c.min_inputs)
        }
        _ => return Ok(()),
    };
    Err(Diagnostic::error("E320", m).at(&b.origin.span).path(&b.path).types(want, wires).contract(&c.evidence))
}

/// Whether every wire carries the family that its input takes.
fn wire_families(p: &Program, t: &Target, b: &Binding, x: &Native, c: &Contract) -> Res<()> {
    for (i, w) in x.inputs.iter().enumerate().filter_map(|(i, w)| Some((i, w.as_ref()?))) {
        let src = &p.bindings[w.node];
        let family = match (&src.ty, &src.rhs) {
            (Ty::Op(k), _) => t.outlet(k, w.out as usize),
            (Ty::Fam(_), Rhs::Native(y)) => t.outlet(&y.class, w.out as usize),
            (Ty::Fam(f), _) => Some(f.as_str()),
            _ => None,
        };
        if let (Some(want), Some(got)) = (t.inlet(&x.class, i).or(c.input_family.as_deref()), family)
            && want != got
            && !["OP", "COMP"].contains(&got)
        {
            return Err(Diagnostic::error("E320", format!("input {i} of {} takes a {want} wire, found {got}", x.class))
                .at(&b.origin.span)
                .path(&b.path)
                .types(want, got)
                .contract(&c.evidence));
        }
    }
    Ok(())
}

/// Components that a renderer is told to draw, and of which nothing or more than the program is drawn. Only warnings:
/// a person may have set flags that the program does not name.
pub fn drawn(p: &Program, t: &Target) -> Vec<Diagnostic> {
    use crate::graph::{FLAG, INITIAL, container};
    let Some(flag) = t.flags().iter().find(|f| f.name == "render").map(|f| format!("{FLAG}{}", f.attribute)) else { return vec![] };
    let mut out = vec![];
    for b in p.bindings.iter().filter(|b| is_component(&b.path)) {
        let Rhs::Native(home) = &b.rhs else { continue };
        let Some(k) = t.contents(&home.class).filter(|k| !k.draws.is_empty()) else { continue };
        let names = |x: &Binding| {
            let Rhs::Native(n) = &x.rhs else { return false };
            let holds = |v: &PVal| match v {
                PVal::Ref(v) => *v == b.id,
                PVal::Refs(v) => v.contains(&b.id),
                _ => false,
            };
            let chosen = |q: &(String, PVal, _)| holds(&q.1) && k.drawn_by.contains(&format!("{}.{}", n.class, q.0));
            n.params.iter().any(chosen)
        };
        if !p.bindings.iter().any(names) {
            continue;
        }
        let inside = p.bindings.iter().filter(|x| container(&x.path) == Some(b.path.as_str())).filter_map(|x| match &x.rhs {
            Rhs::Native(n) => t.catalog.classes.get(&n.class).filter(|c| k.draws.contains(&c.family)).map(|_| n),
            _ => None,
        });
        let inside: Vec<&Native> = inside.collect();
        let set = |n: &&Native| n.params.iter().find(|q| q.0 == flag).map(|q| matches!(q.1, PVal::Set(Atom::Lit(Lit::Bool(true), _))));
        let name = b.path.trim_end_matches("/@");
        let empty = home.params.iter().any(|q| q.0 == INITIAL);
        let (m, fix) = if !inside.is_empty() && inside.iter().all(|n| set(n).is_none()) {
            (
                format!("nothing in `{name}` has the flag that draws it, so it may stay invisible"),
                "add `:flags {:render true :display true}` to the operator that is the shape",
            )
        } else if let (Some(what), false, true) = (&k.brings, empty, inside.iter().any(|n| set(n) == Some(true))) {
            (
                format!("TouchDesigner puts {what} into a new {}, beside what the program makes in `{name}`", home.class),
                "add `:initial :empty` to the component, or remove it by hand",
            )
        } else {
            continue;
        };
        out.push(*Diagnostic::warning("W320", m).at(&b.origin.span).path(&b.path).contract(&k.source).fix(fix, None));
    }
    out
}

/// Two writes to the same external resource need an explicit order.
fn effects(p: &Program, deps: &[Dep]) -> Res<()> {
    // Without a `:resource` the target is unknown: it may be the target of any operator of the same class.
    let writers: Vec<(&Binding, Option<&str>, &str)> = p
        .bindings
        .iter()
        .filter(|b| b.effects.iter().any(|e| e == "ExternalWrite"))
        .map(|b| match &b.rhs {
            Rhs::Native(n) => (b, n.resource.as_deref(), n.class.as_str()),
            Rhs::Foreign { contract, .. } => (b, None, contract.as_str()),
            _ => (b, None, ""),
        })
        .collect();
    if writers.len() < 2 {
        return Ok(());
    }
    let mut out: Vec<Vec<usize>> = vec![vec![]; p.bindings.len()];
    deps.iter().filter(|d| !d.delayed).for_each(|d| out[d.from].push(d.to));
    for (i, (a, ra, ka)) in writers.iter().enumerate() {
        for (b, rb, kb) in &writers[..i] {
            let same = if ra.is_some() && rb.is_some() { ra == rb } else { ka == kb };
            if same && !reaches(&out, a.id, b.id) && !reaches(&out, b.id, a.id) {
                return Err(Diagnostic::error(
                    "E452",
                    format!("`{}` and `{}` may both write {} without a defined order", b.path, a.path, ra.or(*rb).unwrap_or(ka)),
                )
                .at(&a.origin.span)
                .label(&b.origin.span, "other writer")
                .path(&a.path)
                .fix("order them with `:after [...]`, or name distinct targets with `:resource`", None));
            }
        }
    }
    Ok(())
}

/// Whether something leads from `a` to `b`. `out` lists what reads each value.
fn reaches(out: &[Vec<usize>], a: usize, b: usize) -> bool {
    let mut seen = vec![false; out.len()];
    let mut stack = vec![a];
    while let Some(x) = stack.pop() {
        if x == b {
            return true;
        }
        if !std::mem::replace(&mut seen[x], true) {
            stack.extend(&out[x]);
        }
    }
    false
}
