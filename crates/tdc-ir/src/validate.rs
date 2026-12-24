//! Whole-program checks on the logical IR: instantaneous acyclicity and effect ordering.
use crate::graph::is_component;
use crate::ir::*;
use crate::kernel::rank::{Dep, accept_temporal};
use serde_json::Value;
use std::collections::BTreeSet;
use tdc_schema::resolve::{LengthRule, NameRule, Proof, Setting, When, expand_names};
use tdc_schema::schema::{Target, nearest};
use tdc_syntax::diag::{Diagnostic, Res, Severity, Span};
use tdc_types::scalar::Lit;
use tdc_types::types::PyAst;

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
                    // What a component reads of itself is checked by parameter.
                    let mut own = |from: VId, late: bool| {
                        let itself = from == b.id && is_component(&b.path) && matches!(v, PVal::TdExpr { .. });
                        if !itself && !reads_only_settings(p, from, v) {
                            add(from, late);
                        }
                    };
                    drives(&mut own, v, late.contains(k));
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
    component_parameters(p)?;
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
        // A component has the connectors that the program gives it.
        if let Some((class, slots, filled)) = wires.filter(|_| !is_component(&b.path))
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
                tdc_types::types::Ty::Op(k) => t.outlet(k, w.out as usize).map(String::from),
                tdc_types::types::Ty::Fam(f) => match &src.rhs {
                    Rhs::Native(y) => t.outlet(&y.class, w.out as usize).map(String::from),
                    _ => Some(f.clone()),
                },
                _ => None,
            };
            if let (Some(want), Some(got)) = (t.inlet(&x.class, i).or(c.input_family.as_deref()), &family)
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

/// What only the host can tell, one note for each row of the contracts and each question.
#[derive(Default)]
struct Open<'a>(Vec<(&'a Setting, u8, Box<Diagnostic>, usize)>);

impl<'a> Open<'a> {
    fn add(&mut self, s: &'a Setting, question: u8, d: Box<Diagnostic>) {
        match self.0.iter_mut().find(|o| std::ptr::eq(o.0, s) && o.1 == question) {
            Some(o) => o.3 += 1,
            None => self.0.push((s, question, d.contract(&s.source), 0)),
        }
    }

    fn notes(self) -> impl Iterator<Item = Diagnostic> {
        self.0.into_iter().map(|(_, _, mut d, more)| {
            if more > 0 {
                d.message += &format!(" ({more} more like this)");
            }
            *d
        })
    }
}

/// Whether the parameters of one operator agree with each other and with the operators that they name. What is certainly wrong is an error,
/// what is probably a mistake a warning. What only the host can tell is a note, and a value that changes while it runs is nothing at all.
pub fn settings(p: &Program, t: &Target) -> Res<Vec<Diagnostic>> {
    let mut out = vec![];
    let mut open = Open::default();
    for b in &p.bindings {
        let Rhs::Native(n) = &b.rhs else { continue };
        let find = |name: &str| n.params.iter().find(|q| q.0 == name).map(|q| &q.1);
        // Parameters without effect, by the reason, so that one mistake gives one message.
        let mut idle: Vec<(&Setting, &When, Value, Vec<&str>, &Span)> = vec![];
        for (k, v, at) in &n.params {
            for s in t.settings(&n.class, k).filter(|s| counts(s, v)) {
                if let Some(w) = s.when.as_ref().filter(|_| !s.same_length && !s.ranged())
                    && !matches!(v, PVal::KeepObserved | PVal::ResetToDefault)
                {
                    let unset = matches!(find(&w.param), None | Some(PVal::ResetToDefault));
                    if unset && w.otherwise.is_none() {
                        let is = either(&w.is);
                        let m = format!(
                            "`{k}` of {} counts only while `{}` is {is}, and the program leaves that to TouchDesigner",
                            n.class, w.param
                        );
                        let d = Diagnostic::note("N330", m).at(&at.span).path(&b.path);
                        open.add(s, 0, d.fix(format!("set `:{} {is}` if that is meant", w.param), None));
                    }
                    let now = match find(&w.param) {
                        Some(PVal::Set(Atom::Lit(l, _))) => Some(l.json()),
                        Some(PVal::ResetToDefault) | None => w.otherwise.clone(),
                        Some(_) => None,
                    };
                    if let Some(now) = now.filter(|x| !w.is.contains(x)) {
                        match idle.iter_mut().find(|i| std::ptr::eq(i.0, s)) {
                            Some(i) => i.3.push(k),
                            None => idle.push((s, w, now, vec![k], &at.span)),
                        }
                    }
                }
            }
        }
        // Nothing on a page counts while its switch is off, so what else is wrong there is no news.
        let off: BTreeSet<&str> = idle.iter().filter(|i| i.1.otherwise.is_some()).flat_map(|i| i.3.iter().copied()).collect();
        // A range may hold in one mode only, and then the program has to say that this is the mode.
        let in_mode = |s: &Setting| {
            let is = |w: &When| matches!(find(&w.param), Some(PVal::Set(Atom::Lit(l, _))) if w.is.contains(&l.json()));
            !s.ranged() || s.when.iter().all(is)
        };
        // In another mode a value does no harm, whatever it is.
        let asleep: BTreeSet<&str> = idle.iter().flat_map(|i| i.3.iter().copied()).collect();
        for (k, v, at) in n.params.iter().filter(|q| !off.contains(q.0.as_str())) {
            for s in t.settings(&n.class, k).filter(|s| counts(s, v)) {
                let above = s.not_above.as_ref().and_then(|o| Some((o, number(find(o)?)?)));
                let wrong = match (number(v), above) {
                    _ if asleep.contains(k.as_str()) || !in_mode(s) => None,
                    (Some(x), Some((o, y))) if x > y => {
                        Some(format!("{}.{k} is {x}, but it must not be greater than `{o}`, which is {y}", n.class))
                    }
                    (Some(x), _) if !s.runtime && outside(s, x) => Some(format!("{}.{k} is {x}, but it has to be {}", n.class, range(s))),
                    _ => None,
                };
                if let Some(m) = wrong {
                    let d = if s.evidence == Proof::Confirmed { Diagnostic::error("E313", m) } else { Diagnostic::warning("W324", m) };
                    let d = d.at(&at.span).path(&b.path).contract(&s.source);
                    if s.evidence == Proof::Confirmed {
                        return Err(d);
                    }
                    out.push(*d);
                }
                if let (false, PVal::Set(Atom::Lit(Lit::Str(want), _))) = (s.names_from.is_empty(), v)
                    && let Some(d) = name_of(p, t, n, k, want, s)
                {
                    let d = d.at(&at.span).path(&b.path);
                    match d.severity {
                        Severity::Error => return Err(d),
                        Severity::Warning => out.push(*d),
                        Severity::Note => open.add(s, 1, d),
                    }
                }
                if let Some(x) = number(v).filter(|x| s.runtime && outside(s, *x)) {
                    let m = format!("`{k}` of {} is {x}; on some computers or licenses it has to be {}", n.class, range(s));
                    open.add(s, 2, Diagnostic::note("N330", m).at(&at.span).path(&b.path));
                }
                // Somebody may have set the other parameter by hand, so this is never certain.
                let given = |o: &String| !matches!(find(o), None | Some(PVal::ResetToDefault));
                if !s.needs.is_empty() && !s.needs.iter().any(given) {
                    let known = |o: &&String| t.catalog.classes.get(&n.class).is_some_and(|c| c.params.contains_key(o));
                    let all: Vec<String> = s.needs.iter().filter(known).map(|o| format!("`:{o}`")).collect();
                    let few = all.iter().take(3).cloned().collect::<Vec<_>>().join(" or ");
                    let is = either(&s.value);
                    let m = format!("`{k}` of {} is {is}, but the program does not set {few}, which that needs", n.class);
                    let d = Diagnostic::warning("W325", m).at(&at.span).path(&b.path).contract(&s.source);
                    out.push(*d.fix(format!("add {few}"), None));
                }
            }
        }
        let mut sizes: Vec<(&Setting, &str, u64, VId, &Span)> = vec![];
        let mut dark: Vec<(&Setting, &str, VId, &Span)> = vec![];
        for (k, v, at) in n.params.iter().filter(|q| !off.contains(q.0.as_str())) {
            if let (PVal::Ref(v), Some(s)) = (
                v,
                t.settings(&n.class, k).find(|s| {
                    s.same_length
                        && s.when.iter().all(|w| matches!(find(&w.param), Some(PVal::Set(Atom::Lit(l, _))) if w.is.contains(&l.json())))
                }),
            ) {
                match length(p, t, *v, 0) {
                    Some(size) => sizes.push((s, k, size, *v, &at.span)),
                    None => dark.push((s, k, *v, &at.span)),
                }
            }
        }
        // One operator that stands in two parameters is as long as itself.
        if let Some(d) = dark.iter().find(|d| dark.iter().any(|x| x.2 != d.2) || !sizes.is_empty()) {
            let m = format!(
                "`{}` of {} takes instances from `{}`; only TouchDesigner knows whether all sources are equally long",
                d.1,
                n.class,
                p.path(d.2)
            );
            open.add(d.0, 3, Diagnostic::note("N330", m).at(d.3).path(&b.path));
        }
        if let Some((a, c)) = sizes.first().and_then(|a| Some((a, sizes.iter().find(|c| c.2 != a.2)?))) {
            let m = format!(
                "`{}` takes {} instances from `{}`, but `{}` takes {} from `{}`; all sources have to be equally long",
                a.1,
                a.2,
                p.path(a.3),
                c.1,
                c.2,
                p.path(c.3)
            );
            out.push(*Diagnostic::warning("W323", m).at(c.4).path(&b.path).contract(&a.0.source));
        }
        for (s, w, now, names, at) in idle.iter().filter(|i| i.1.otherwise.is_some() || !i.3.iter().all(|k| off.contains(k))) {
            let more = names.len().saturating_sub(3);
            let list = names.iter().take(3).map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
            let list = if more > 0 { format!("{list} and {more} more") } else { list };
            let is = either(&w.is);
            let m = format!(
                "{list} of {} {} no effect while `{}` is {}",
                n.class,
                if names.len() > 1 { "have" } else { "has" },
                w.param,
                either(std::slice::from_ref(now))
            );
            let d = Diagnostic::warning("W321", m).at(at).path(&b.path).contract(&s.source);
            out.push(*d.fix(format!("set `:{} {is}`, or leave the others out", w.param), None));
        }
    }
    out.extend(open.notes());
    Ok(out)
}

/// The number that a program fixes for a parameter.
fn number(v: &PVal) -> Option<f64> {
    match v {
        PVal::Set(Atom::Lit(l, _)) => l.json().as_f64(),
        _ => None,
    }
}

/// Whether a row speaks about this value of its parameter.
fn counts(s: &Setting, v: &PVal) -> bool {
    s.value.is_empty() || matches!(v, PVal::Set(Atom::Lit(l, _)) if s.value.contains(&l.json()))
}

fn outside(s: &Setting, x: f64) -> bool {
    s.min.is_some_and(|m| x < m) || s.max.is_some_and(|m| x > m)
}

fn range(s: &Setting) -> String {
    let end = |m: Option<f64>, word: &str| m.map(|m| format!("{word} {m}"));
    [end(s.min, "at least"), end(s.max, "at most")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

/// Values in words: `"a" or "b"`.
fn either(v: &[Value]) -> String {
    v.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), |s| format!("{s:?}"))).collect::<Vec<_>>().join(" or ")
}

/// What is wrong with the names of channels in a parameter, or a note if nobody can know that.
fn name_of(p: &Program, t: &Target, n: &Native, k: &str, want: &str, s: &Setting) -> Option<Box<Diagnostic>> {
    // A number selects a column or channel by its place, and a pattern may stand for several.
    let all = expand_names(want).filter(|v| !v.is_empty())?;
    if all.iter().any(|w| w.parse::<f64>().is_ok() || w.contains(['/', ':'])) {
        return None;
    }
    // The parameters of a later block belong together.
    let index = t.catalog.classes.get(&n.class).and_then(|c| c.params.block(k));
    let own = |f: &String| match (&index, f.strip_prefix(index.as_ref().map_or("", |i| i.sequence.as_str()))) {
        (Some(i), Some(rest)) if rest.starts_with('0') => format!("{}{}{}", i.sequence, i.index, &rest[1..]),
        _ => f.clone(),
    };
    let input = |f: &str| f.strip_prefix('@').and_then(|i| i.parse::<usize>().ok());
    let source = s.names_from.iter().find_map(|f| match input(f) {
        // Another output than the first has other channels.
        Some(i) => n.inputs.get(i)?.as_ref().map(|w| Some(w.node).filter(|_| w.out == 0)),
        None => n.params.iter().find(|q| q.0 == own(f)).map(|q| if let PVal::Ref(v) = q.1 { Some(v) } else { None }),
    });
    let name = |f: &String| if input(f).is_some() { "a wire".into() } else { format!("`:{}`", own(f)) };
    let from = s.names_from.iter().map(name).collect::<Vec<_>>().join(" or ");
    let Some(v) = source else {
        let m = format!("`{k}` names {want:?}, but the program gives no operator to take it from");
        return Some(Diagnostic::warning("W322", m).contract(&s.source).fix(format!("add {from}"), None));
    };
    let v = v?;
    let Some((known, sure)) = channels(p, t, v, 0) else {
        let m = format!("`{k}` takes {want:?} from `{}`; only TouchDesigner knows whether that is there", p.path(v));
        return Some(Diagnostic::note("N330", m));
    };
    // Brackets are a pattern: it takes what is there, so one of its names is enough.
    let there = |w: &&str| expand_names(w).is_none_or(|v| v.iter().any(|n| known.contains(n)));
    let miss = want.split_whitespace().find(|w| !there(w))?;
    // Only a single plain name is certain. Several, or a pattern, may mean something else here than in the parameters that make channels.
    let alone = miss == want && all.len() == 1;
    let sure = sure && alone;
    let want = miss;
    let list = known.iter().take(8).map(String::as_str).collect::<Vec<_>>().join(", ");
    let more = if known.len() > 8 { " and more" } else { "" };
    let m = format!("`{k}` takes {want:?} from `{}`, which has only {list}{more}", p.path(v));
    let d = if sure && s.evidence == Proof::Confirmed { Diagnostic::error("E313", m) } else { Diagnostic::warning("W322", m) };
    let d = d.contract(&s.source);
    Some(match nearest(want, known.iter().map(String::as_str)) {
        // The text holds other names too, so an editor must not replace all of it.
        Some(n) => d.fix(format!("did you mean {n:?}?"), alone.then(|| format!("{n:?}"))),
        None => d,
    })
}

/// Number of samples or pixels of an operator, if the program fixes it.
fn length(p: &Program, t: &Target, v: VId, depth: usize) -> Option<u64> {
    let Rhs::Native(n) = &p.bindings.get(v).filter(|_| depth < 32)?.rhs else { return None };
    let rule = t.length(&n.class)?;
    let value = |name: &str| match n.params.iter().find(|q| q.0 == name) {
        Some((_, PVal::Set(Atom::Lit(l, _)), _)) => Some(l.json()),
        _ => None,
    };
    if !rule.requires.iter().all(|(k, want)| value(k).as_ref() == Some(want)) {
        return None;
    }
    match &rule.rule {
        LengthRule::Params(_) if !n.inputs.is_empty() => None,
        LengthRule::Params(all) => all.iter().map(|k| value(k)?.as_u64()).try_fold(1u64, |a, b| a.checked_mul(b?)),
        LengthRule::Input(i) => length(p, t, n.inputs.get(*i)?.as_ref().filter(|w| w.out == 0)?.node, depth + 1),
    }
}

/// Names of the channels of an operator and whether they are certain, or nothing where the program does not tell.
fn channels(p: &Program, t: &Target, v: VId, depth: usize) -> Option<(Vec<String>, bool)> {
    let Rhs::Native(n) = &p.bindings.get(v).filter(|_| depth < 32)?.rhs else { return None };
    let rule = t.channel_names(&n.class)?;
    if n.params.iter().any(|q| rule.unless.contains(&q.0)) {
        return None;
    }
    let sure = rule.evidence == Proof::Confirmed;
    let text = |name: &str| match n.params.iter().find(|q| q.0 == name) {
        Some((_, PVal::Set(Atom::Lit(Lit::Str(s), _)), _)) => Some(s.as_str()),
        _ => None,
    };
    let input = |i: &Option<PortRef>| channels(p, t, i.as_ref().filter(|i| i.out == 0)?.node, depth + 1);
    Some(match &rule.rule {
        NameRule::Fixed(v) => (v.clone(), sure),
        // With an input the operator may pass on what comes in.
        NameRule::Param(k) => (n.inputs.is_empty().then(|| expand_names(text(k)?))??, sure),
        NameRule::Numbered(name, value) => {
            let c = t.catalog.classes.get(&n.class)?;
            let first = |k: &str| c.params.block(k).map_or((k.to_string(), 0), |b| (b.first, b.index));
            let mut all = BTreeSet::new();
            for (k, ..) in &n.params {
                let (f, i) = first(k);
                if f == *name || f == *value {
                    all.insert(i);
                }
            }
            let one = |i: &u32| text(&if *i == 0 { name.clone() } else { name.replacen('0', &i.to_string(), 1) }).map(String::from);
            let plain = |v: &Vec<String>| !v.is_empty() && v.iter().all(|n| expand_names(n).is_some_and(|x| x == [n.clone()]));
            let v = all.iter().map(one).collect::<Option<Vec<_>>>().filter(plain)?;
            (v, sure)
        }
        NameRule::Input(i) => {
            let (v, s) = input(n.inputs.get(*i)?)?;
            (v, s && sure)
        }
        NameRule::Inputs => {
            let all = n.inputs.iter().map(input).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty())?;
            let s = sure && all.iter().all(|x| x.1);
            let v: Vec<String> = all.into_iter().flat_map(|x| x.0).collect();
            // Equal names get new ones, which nobody describes.
            (Some(v).filter(|v| v.iter().collect::<BTreeSet<_>>().len() == v.len())?, s)
        }
    })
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
