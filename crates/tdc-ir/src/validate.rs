//! Whole-program checks on the logical IR: instantaneous acyclicity and effect ordering.
use crate::ir::*;
use crate::kernel::rank::{Dep, accept_temporal};
use std::collections::BTreeSet;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// Result of validation, kept with the build.
#[derive(Clone, Debug, Default)]
pub struct Certificate {
    /// Rank of every binding; an evaluation order for one tick.
    pub ranks: Vec<u64>,
    /// Properties that could not be proven from the catalog and adapters.
    pub unresolved: Vec<String>,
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
        PVal::Bind { target, .. } => add(*target, false),
        PVal::TdExpr { reads, .. } => reads.iter().for_each(|r| add(r.1, false)),
        PVal::PyExpr { reads, .. } => reads.iter().for_each(|r| add(r.0, false)),
        _ => {}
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
            Rhs::Native(x) => {
                x.inputs.iter().flatten().for_each(|i| add(i.node, false));
                x.after.iter().for_each(|v| add(*v, false));
                let late = t.adapters.classes.get(&x.class).map(|c| c.delayed_params.as_slice()).unwrap_or(&[]);
                for (k, v, _) in &x.params {
                    drives(&mut add, v, late.contains(k));
                }
            }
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
    let mut best: Option<Vec<usize>> = None;
    for start in 0..n {
        let mut prev = vec![usize::MAX; n];
        let mut queue = std::collections::VecDeque::from([start]);
        'search: while let Some(a) = queue.pop_front() {
            for &b in &out[a] {
                if b == start {
                    let mut path = vec![start];
                    let mut x = a;
                    while x != start {
                        path.push(x);
                        x = prev[x];
                    }
                    path.push(start);
                    path.reverse();
                    if best.as_ref().is_none_or(|p| path.len() < p.len()) {
                        best = Some(path);
                    }
                    break 'search;
                }
                if prev[b] == usize::MAX {
                    prev[b] = a;
                    queue.push_back(b);
                }
            }
        }
    }
    best
}

pub fn validate(p: &Program, t: &Target, strict: bool) -> Res<Certificate> {
    let n = p.bindings.len();
    let deps = dependencies(p, t);
    let Some(ranks) = accept_temporal(n, &deps) else {
        let path = find_cycle(n, &deps).unwrap_or_default();
        let names: Vec<String> = path.iter().map(|v| p.path(*v)).collect();
        let mut d = Diagnostic::error("E410", format!("values depend on themselves within one tick: {}", names.join(" -> ")));
        for v in path.iter().skip(1) {
            let o = &p.bindings[*v].origin;
            d = if d.primary.is_none() { d.at(&o.span) } else { d.label(&o.span, "on the cycle") };
        }
        return Err(d.fix("carry the value across frames with `state`/`prev`/`next`", None));
    };
    effects(p, &deps)?;
    let mut unresolved = BTreeSet::new();
    for b in &p.bindings {
        if matches!(b.rhs, Rhs::Foreign { .. }) && b.effects.iter().any(|e| e == "Unknown") {
            unresolved.insert(format!("{}: the state and dependencies of foreign code are not declared", b.path));
        }
        if let Rhs::External(name) = &b.rhs
            && !p.independent.contains(name)
        {
            unresolved.insert(format!(
                "{}: the inputs of external operator {name:?} are not known, so a cycle through it cannot be excluded",
                b.path
            ));
        }
        let wires = match &b.rhs {
            Rhs::Native(x) => Some((x.class.as_str(), x.inputs.len(), x.inputs.iter().flatten().count())),
            Rhs::Foreign { contract, inputs, .. } => p.externs.get(contract).map(|e| (e.operator.as_str(), inputs.len(), inputs.len())),
            _ => None,
        };
        if let Some((class, slots, filled)) = wires
            && let Some((least, most, evidence)) = t.takes(class)
            && (filled < least || slots > most)
        {
            let (m, want, found) = if filled < least {
                (format!("{class} needs at least {least} wire(s), found {filled}"), least, filled)
            } else {
                (format!("{class} accepts at most {most} wires, found {slots}"), most, slots)
            };
            return Err(Diagnostic::error("E320", m).at(&b.origin.span).path(&b.path).types(want, found).contract(evidence));
        }
        let Rhs::Native(x) = &b.rhs else { continue };
        for (k, v, _) in &x.params {
            if matches!(v, PVal::PyExpr { reads, .. } if reads.is_empty()) {
                unresolved
                    .insert(format!("{}: the expression on `{k}` declares no `:reads`, so a cycle through it cannot be excluded", b.path));
            }
        }
        let Some(c) = t.adapters.classes.get(&x.class) else {
            unresolved.insert(format!("{}: ports, effects and state of {} are unknown", b.path, x.class));
            continue;
        };
        let wires = x.inputs.len();
        if c.max_inputs.is_some_and(|m| wires > m as usize) {
            let m = c.max_inputs.unwrap_or(0);
            return Err(Diagnostic::error("E320", format!("{} accepts at most {m} wires, found {wires}", x.class))
                .at(&b.origin.span)
                .path(&b.path)
                .types(m, wires)
                .contract(&c.evidence));
        }
        if x.inputs.iter().flatten().count() < c.min_inputs as usize {
            return Err(Diagnostic::error("E320", format!("{} needs at least {} wire(s)", x.class, c.min_inputs))
                .at(&b.origin.span)
                .path(&b.path)
                .types(c.min_inputs, wires)
                .contract(&c.evidence));
        }
        for (i, w) in x.inputs.iter().enumerate() {
            let Some(w) = w else { continue };
            let src = &p.bindings[w.node];
            let family = match &src.ty {
                tdc_types::types::Ty::Op(k) => t.catalog.classes.get(k).map(|k| k.family.clone()),
                tdc_types::types::Ty::Fam(f) => match &src.rhs {
                    Rhs::Native(y) => t.catalog.classes.get(&y.class).map(|k| k.family.clone()),
                    _ => Some(f.clone()),
                },
                _ => None,
            };
            if let (Some(want), Some(got)) = (&c.input_family, &family)
                && want != got
                && got != "OP"
            {
                return Err(Diagnostic::error("E320", format!("input {i} of {} takes a {want} wire, found {got}", x.class))
                    .at(&b.origin.span)
                    .path(&b.path)
                    .types(want, got)
                    .contract(&c.evidence));
            }
        }
    }
    if strict && !unresolved.is_empty() {
        let first = unresolved.iter().next().cloned().unwrap_or_default();
        return Err(Diagnostic::error("W312", format!("strict mode: {first}")));
    }
    Ok(Certificate { ranks, unresolved: unresolved.into_iter().collect() })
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
    let reaches = |a: usize, b: usize| {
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
    };
    for (i, (a, ra, ka)) in writers.iter().enumerate() {
        for (b, rb, kb) in &writers[..i] {
            let same = if ra.is_some() && rb.is_some() { ra == rb } else { ka == kb };
            if same && !reaches(a.id, b.id) && !reaches(b.id, a.id) {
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
