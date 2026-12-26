//! Whole-program checks on the logical IR: instantaneous acyclicity and effect ordering.
mod provides;
mod settings;

pub use settings::settings;

use crate::contracts::uses;
use crate::flow::{Flow, Need, Place, Uses};
use crate::graph::is_component;
use crate::ir::*;
use crate::kernel::rank::{Dep, accept_temporal};
use std::collections::BTreeSet;
use tdc_schema::resolve::{Fit, Wires};
use tdc_schema::schema::{Contract, Target};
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
        PVal::Export(v) => add(*v, false),
        PVal::TdExpr { reads, .. } | PVal::Opaque { reads, .. } => reads.iter().for_each(|r| add(r.1, false)),
        PVal::PyExpr { reads, .. } => reads.iter().for_each(|r| add(r.0, false)),
        _ => {}
    }
}

/// Parameters of `me` that an expression reads.
fn own_parameters<'b>(reads: &[(String, VId)], body: &'b PyAst, me: VId, out: &mut Vec<&'b str>) {
    reads.iter().filter(|r| r.1 == me).for_each(|r| uses(body, &r.0, out, &mut false));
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

/// What the value of a parameter needs.
fn needs(v: &PVal, late: bool) -> Vec<Need<'_>> {
    let data = |from: &VId| Need::Data { from: *from, late: false };
    match v {
        PVal::Set(Atom::Val(v)) | PVal::Export(v) => vec![data(v)],
        PVal::Ref(v) => vec![Need::Named { it: *v, late }],
        PVal::Refs(v) => v.iter().map(|v| Need::Named { it: *v, late }).collect(),
        PVal::Bind { target, param } => vec![Need::Value { of: *target, param }],
        PVal::TdExpr { reads, body } => {
            let one = |(k, of): &(String, VId)| {
                let (mut params, mut whole) = (vec![], false);
                uses(body, k, &mut params, &mut whole);
                let values = params.into_iter().map(|param| Need::Value { of: *of, param });
                values.chain(whole.then(|| data(of))).collect::<Vec<_>>()
            };
            reads.iter().flat_map(one).collect()
        }
        // Nobody knows what a file reads of the operators that it declares.
        PVal::PyExpr { reads, .. } => reads.iter().map(|r| data(&r.0)).collect(),
        PVal::Opaque { reads, .. } => reads.iter().map(|r| data(&r.1)).collect(),
        _ => vec![],
    }
}

/// What every binding needs, parameter by parameter.
fn everything<'a>(p: &'a Program, t: &Target, deps: &[Dep]) -> Vec<Uses<'a>> {
    let mut all: Vec<Uses> = p.bindings.iter().map(|_| Uses::default()).collect();
    let data = |from: VId, late: bool| Need::Data { from, late };
    for b in &p.bindings {
        let u = &mut all[b.id];
        if let Rhs::Native(x) = &b.rhs {
            let late = t.delays_wires(&x.class);
            u.class = &x.class;
            u.data = x.inputs.iter().flatten().map(|i| data(i.node, late)).chain(x.after.iter().map(|v| data(*v, false))).collect();
            u.params = x.params.iter().map(|(k, v, _)| (k.as_str(), needs(v, t.delays(&x.class, k)))).collect();
        }
        u.params.retain(|p| !p.1.is_empty());
    }
    let computed = |i: usize| !matches!(p.bindings[i].rhs, Rhs::Native(_));
    deps.iter().filter(|d| computed(d.to)).for_each(|d| all[d.to].data.push(data(d.from, d.delayed)));
    all
}

/// Operators that need each other, although no value depends on itself. TouchDesigner says only that a change of data or of a parameter makes the
/// readers cook, not that it always tells the two apart, so this stays open.
fn entangled(p: &Program, deps: &[Dep]) -> Vec<Vec<VId>> {
    let n = p.bindings.len();
    if accept_temporal(n, deps).is_some() {
        return vec![];
    }
    let (mut out, mut back) = (vec![vec![]; n], vec![vec![]; n]);
    for d in deps.iter().filter(|d| !d.delayed && d.from != d.to) {
        out[d.from].push(d.to);
        back[d.to].push(d.from);
    }
    let mut groups: Vec<Vec<VId>> = vec![];
    for i in 0..n {
        if !groups.iter().any(|g| g.contains(&i)) {
            let (to, from) = (all_from(&out, i), all_from(&back, i));
            groups.push((i..n).filter(|j| to[*j] && from[*j]).collect());
        }
    }
    groups.retain(|g| g.len() > 1);
    groups
}

/// Warnings about operators that need each other without a circle of values.
pub fn unconfirmed_loops(p: &Program, t: &Target) -> Vec<Diagnostic> {
    let one = |g: Vec<VId>| {
        let d = Diagnostic::warning("W312", loop_text(p, &g)).at(&p.bindings[g[0]].origin.span).path(&p.path(g[0]));
        let params = |i: &VId| if let Rhs::Native(x) = &p.bindings[*i].rhs { Some((x.class.as_str(), &x.params)) } else { None };
        let row = g.iter().filter_map(params).flat_map(|(c, v)| v.iter().filter_map(move |v| t.reads(c, &v.0))).next();
        *match row {
            Some(r) => d.contract(&r.source),
            None => d,
        }
    };
    entangled(p, &dependencies(p, t)).into_iter().map(one).collect()
}

fn loop_text(p: &Program, g: &[VId]) -> String {
    // Reads and calculations between them have no meaning for a reader.
    let operator = |i: &&VId| matches!(p.bindings[**i].rhs, Rhs::Native(_));
    let names: Vec<String> = g.iter().filter(operator).map(|i| p.path(*i)).collect();
    format!(
        "{} need each other. No value depends on itself, but it is not confirmed that TouchDesigner cooks them without a loop",
        names.join(", ")
    )
}

/// Every dependency between operators as a whole. Only certified time crossings are marked as delayed.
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

/// Shortest instantaneous cycle through one of `starts`, for the diagnostic.
pub fn find_cycle(n: usize, deps: &[Dep], starts: impl Iterator<Item = usize>) -> Option<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![vec![]; n];
    for d in deps.iter().filter(|d| !d.delayed && d.from < n && d.to < n) {
        out[d.from].push(d.to);
    }
    // The first of several that are equally short.
    starts.filter_map(|start| cycle_from(&out, start)).min_by_key(Vec::len)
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
    let flow = Flow::of(&everything(p, t, &deps), t);
    let Some(ranks) = flow.ranks() else { return Err(cycle_error(p, &flow)) };
    effects(p, &deps)?;
    let mut unresolved = BTreeSet::from_iter(t.gaps());
    unresolved.extend(entangled(p, &deps).iter().map(|g| loop_text(p, g)));
    for b in &p.bindings {
        unknown_facts(p, t, b, &mut unresolved);
        if let Some(d) = host_ports(t, b).filter(Diagnostic::is_error) {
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

fn cycle_error(p: &Program, flow: &Flow) -> Box<Diagnostic> {
    let path = flow.cycle().unwrap_or_default();
    let name = |(v, k): &Place| k.map_or(p.path(*v), |k| format!("{}.{k}", p.path(*v)));
    let names: Vec<String> = path.iter().map(name).collect();
    let mut d = Diagnostic::error("E410", format!("values depend on themselves within one tick: {}", names.join(" -> ")));
    let params = |v: usize| if let Rhs::Native(x) = &p.bindings[v].rhs { Some(&x.params) } else { None };
    for (v, k) in path.iter().skip(1) {
        let at = k.and_then(|k| params(*v)?.iter().find(|x| x.0 == k)).map_or(&p.bindings[*v].origin, |x| &x.2);
        d = if d.primary.is_none() { d.at(&at.span) } else { d.label(&at.span, "on the cycle") };
    }
    d.fix("carry the value across frames with `state`/`prev`/`next`", None)
}

/// What the catalog and the adapters do not tell about a value.
fn unknown_facts(p: &Program, t: &Target, b: &Binding, out: &mut BTreeSet<String>) {
    match &b.rhs {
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
            for (k, ..) in x.params.iter().filter(|q| matches!(&q.1, PVal::Opaque { reads, .. } if reads.is_empty())) {
                out.insert(format!("{}: the opaque value of `{k}` is not interpreted, so nobody knows what it reads", b.path));
            }
            if b.effects.iter().any(|e| e == "HostCode") {
                out.insert(format!("{}: {} runs code, so nobody knows its state and what it reads", b.path, x.class));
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
    p.bindings.iter().filter_map(|b| host_ports(t, b)).filter(|d| !d.is_error()).collect()
}

/// The number of wires that the host itself takes: an error where this build and platform said so, a warning where others did.
fn host_ports(t: &Target, b: &Binding) -> Option<Diagnostic> {
    let wires = match &b.rhs {
        Rhs::Native(x) => Some((x.class.as_str(), x.inputs.len(), x.inputs.iter().flatten().count())),
        _ => None,
    };
    // A component has the connectors that the program gives it.
    let (class, slots, filled) = wires.filter(|_| !is_component(&b.path))?;
    let takes = t.takes(class)?;
    let (m, want, found) = match takes.wires(filled, slots)? {
        Wires::Few(least) => (format!("{class} needs at least {least} wire(s), found {filled}"), least, filled),
        Wires::Many(most) => (format!("{class} accepts at most {most} wires, found {slots}"), most, slots),
    };
    let d = match takes.elsewhere {
        None => Diagnostic::error("E320", m),
        Some(other) => Diagnostic::warning("W312", format!("{m}; that is known for {other}, not for {}", t.catalog.target())),
    };
    Some(*d.at(&b.origin.span).path(&b.path).types(want, found).contract(takes.evidence))
}

/// The number of wires in the contract of the class.
fn contract_ports(b: &Binding, x: &Native, c: &Contract) -> Res<()> {
    let wires = x.inputs.len();
    let (m, want) = match c.takes().wires(x.inputs.iter().flatten().count(), wires) {
        None => return Ok(()),
        Some(Wires::Many(most)) => (format!("{} accepts at most {most} wires, found {wires}", x.class), most),
        Some(Wires::Few(least)) => (format!("{} needs at least {least} wire(s)", x.class), least),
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
        if let (Some(want), Some(got)) = (t.input_family(&x.class, i), family)
            && t.carries_wire(&x.class, i, family) == Fit::No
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

/// Components that are clones of another one and hold operators of the program: TouchDesigner replaces those by copies of the master's.
pub fn replaced(p: &Program) -> Vec<Diagnostic> {
    use crate::graph::{CLONE, container};
    let mut out = vec![];
    for b in p.bindings.iter().filter(|b| is_component(&b.path)) {
        let Rhs::Native(home) = &b.rhs else { continue };
        let of_another = home.params.iter().any(|q| q.0 == CLONE && !matches!(&q.1, PVal::Ref(v) if *v == b.id));
        // Whoever says something about cloning itself, such as that it is off, knows.
        let told = home.params.iter().any(|q| q.0 == "enablecloning");
        if of_another && !told && p.bindings.iter().any(|x| container(&x.path) == Some(b.path.as_str())) {
            let name = b.path.trim_end_matches("/@");
            let m = format!("`{name}` is a clone, so TouchDesigner replaces what the program makes in it by copies from its master");
            let fix =
                format!("leave the contents out, `(td/{} :clone ...)`, or leave `:clone` out and use a function for both", home.class);
            out.push(*Diagnostic::warning("W320", m).at(&b.origin.span).path(&b.path).fix(fix, None));
        }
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
            // In both directions is no order either.
            if same && all_from(&out, a.id)[b.id] == all_from(&out, b.id)[a.id] {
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

/// Everything that something leads to from `a`, and `a` itself. `out` lists what reads each value.
fn all_from(out: &[Vec<usize>], a: usize) -> Vec<bool> {
    let mut seen = vec![false; out.len()];
    let mut stack = vec![a];
    while let Some(x) = stack.pop() {
        if !std::mem::replace(&mut seen[x], true) {
            stack.extend(&out[x]);
        }
    }
    seen
}
