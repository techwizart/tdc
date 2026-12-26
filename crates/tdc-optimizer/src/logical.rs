//! Passes over the logical program.
use crate::facts::Facts;
use crate::report::{Eliminated, Moved, Report};
use crate::rules::{Rewrite, rewrite, same_literal};
use crate::{OptLevel, Options};
use std::collections::HashMap;
use tdc_ir::ir::*;
use tdc_ir::kernel::live::live_set;
use tdc_ir::validate::dependencies;
use tdc_schema::schema::Target;
use tdc_syntax::diag::Res;
use tdc_types::scalar::{Lit, apply};

/// Limit on the operations that one loop may take to be computed at build time.
const LOOP_STEPS: usize = 100_000;

/// A value that the compiler computes itself: no effect, no state, no authored operator. Only these are optimized.
pub(crate) fn computed(b: &Binding) -> bool {
    b.effects.is_empty() && matches!(b.rhs, Rhs::Prim(..) | Rhs::Const(_) | Rhs::Region { .. } | Rhs::Project(..))
}

struct Simplify<'a> {
    facts: Facts,
    options: &'a Options,
    report: &'a mut Report,
    /// Replacement of each value that lost its readers in this run.
    moved: HashMap<VId, Atom>,
    /// Results of loops that were computed at build time.
    loops: HashMap<VId, Vec<Lit>>,
    changed: bool,
}

impl Simplify<'_> {
    fn resolve(&self, a: &mut Atom) {
        while let Atom::Val(v) = a {
            match self.moved.get(v) {
                Some(b) => *a = b.clone(),
                None => break,
            }
        }
    }

    /// Lets every reader of `b` use `with`. Either all of them can, or nothing happens.
    fn replace(&mut self, p: &mut Program, i: VId, rule: &'static str, mut with: Atom, drops: &[Atom]) {
        self.resolve(&mut with);
        if let Atom::Lit(_, origin) = &mut with {
            // The literal now stands for a computed value; an edit of that value has no single place in the source.
            *origin = None;
        }
        let path = p.bindings[i].path.clone();
        let readers = self.facts.readers[i];
        if readers.count == 0
            || matches!((&p.bindings[i].rhs, &with), (Rhs::Const(k), Atom::Lit(l, _)) if same_literal(k, l) && !self.movable(i, true))
        {
            return;
        }
        if self.options.protects(&path) {
            return self.report.skip(&path, rule, "it has a manual override");
        }
        if let Some(a) = drops.iter().find(|a| !self.facts.droppable(a)) {
            let what = if let Atom::Val(v) = a { p.path(*v) } else { String::new() };
            return self.report.skip(
                &path,
                rule,
                format!("{what} would lose a reader, and state, an operator or a failure may lie behind it"),
            );
        }
        if let Atom::Val(v) = with
            && (v == i || p.bindings[v].ty != p.bindings[i].ty)
        {
            return self.report.skip(&path, rule, "the types differ");
        }
        if self.movable(i, matches!(with, Atom::Lit(..))) {
            let shown = match &with {
                Atom::Val(v) => p.path(*v),
                Atom::Lit(l, _) => l.to_string(),
            };
            let to = if let Atom::Val(v) = with { Moved::To(p.path(v)) } else { Moved::Literal(shown.clone()) };
            self.report.apply(rule, &path, shown);
            self.report.moved.insert(path, (rule, to));
            if let Atom::Val(v) = with {
                self.facts.readers[v].join(readers);
            }
            self.moved.insert(i, with);
            self.changed = true;
        } else if let Atom::Lit(l, _) = with {
            // The operator stays where it is and becomes a constant.
            self.report.apply(rule, &path, l.to_string());
            retire(&mut p.bindings[i].rhs, self.report);
            p.bindings[i].rhs = Rhs::Const(l);
            self.changed = true;
        } else {
            self.report.skip(&path, rule, readers.needs.unwrap_or("it drives a parameter"));
        }
    }

    /// Every reader accepts another source. A parameter that follows a signal keeps following one.
    fn movable(&self, i: VId, literal: bool) -> bool {
        let r = self.facts.readers[i];
        r.needs.is_none() && !(literal && r.drives)
    }

    fn prim(&mut self, p: &mut Program, i: VId) {
        let Rhs::Prim(op, a) = &p.bindings[i].rhs else { return };
        let (op, a) = (op.clone(), a.clone());
        let found = {
            let kept = |x: &Atom| {
                if let Atom::Val(v) = x { p.bindings.get(*v).filter(|b| computed(b) && !self.options.protects(&b.path)) } else { None }
            };
            // Reading past an operand is allowed only when the operand then disappears.
            let inner = |x: &Atom| kept(x).filter(|b| self.facts.readers[b.id].count == 1);
            rewrite(&op, &a, &kept, &inner)
        };
        let path = p.bindings[i].path.clone();
        match found {
            Some(Rewrite::Same { rule, with, drops }) => {
                let conversion = matches!(op.as_str(), "f32" | "f64" | "int") && rule == "redundant-conversion";
                // Most conversions do convert. Only an unchanged type makes one redundant.
                if conversion && matches!(with, Atom::Val(v) if p.bindings[v].ty != p.bindings[i].ty) {
                    return;
                }
                self.replace(p, i, rule, with, &drops);
            }
            Some(Rewrite::Operand { rule, with }) if !self.options.protects(&path) => {
                let shown = if let Atom::Val(v) = &with { p.path(*v) } else { String::new() };
                self.report.apply(rule, &path, format!("{op}({shown})"));
                if let Atom::Val(v) = with {
                    self.facts.readers[v].count += 1;
                }
                p.bindings[i].rhs = Rhs::Prim(op, vec![with]);
                self.changed = true;
            }
            _ => {
                if op == "+"
                    && a.iter()
                        .any(|x| matches!(x, Atom::Lit(l, _) if l.f64().is_some_and(|k| k.to_bits() == 0) && !matches!(l, Lit::Int(_))))
                {
                    self.report.skip(&path, "neutral-operand", "adding 0.0 turns -0.0 into 0.0");
                }
            }
        }
    }

    fn project(&mut self, p: &mut Program, i: VId, region: VId, k: usize) {
        if let Some(r) = self.loops.get(&region) {
            let l = r[k].clone();
            return self.replace(p, i, "fold-loop", Atom::Lit(l, None), &[]);
        }
        let Rhs::Region { init, body, cond: Some(Atom::Lit(Lit::Bool(false), _)), .. } = &p.bindings[region].rhs else { return };
        let with = init[k].clone();
        // Everything that the body reads from outside is dropped.
        let mut drops = vec![];
        for b in body.clone().iter_mut() {
            b.rhs.visit(&mut |_, s| {
                if let Some(v) = s.id().filter(|v| *v < p.bindings.len()) {
                    drops.push(Atom::Val(v));
                }
            });
        }
        self.replace(p, i, "static-branch", with, &drops);
    }
}

/// Remembers the source literals of a value that goes away.
fn retire(rhs: &mut Rhs, r: &mut Report) {
    rhs.visit(&mut |_, s| {
        if let Slot::Atom(Atom::Lit(_, Some(o))) = s {
            r.retired.insert(o.span.clone());
        }
    });
}

/// Runs a loop whose operands are all known. `None`: something is dynamic, fails, is not finite or takes too long.
fn run(rhs: &Rhs) -> Option<Vec<Lit>> {
    let Rhs::Region { max, init, params, body, cond, yields } = rhs else { return None };
    fn get(env: &HashMap<VId, Lit>, a: &Atom) -> Option<Lit> {
        match a {
            Atom::Lit(l, _) => Some(l.clone()),
            Atom::Val(v) => env.get(v).cloned(),
        }
    }
    let mut env = HashMap::new();
    let mut carry: Vec<Lit> = init.iter().map(|a| get(&env, a)).collect::<Option<_>>()?;
    if (*max as usize).saturating_mul(body.len()) > LOOP_STEPS {
        return None;
    }
    for _ in 0..*max {
        env.extend(params.iter().copied().zip(carry.iter().cloned()));
        for b in body {
            match &b.rhs {
                Rhs::Argument => {}
                Rhs::Prim(op, a) if b.effects.is_empty() => {
                    let a = a.iter().map(|x| get(&env, x)).collect::<Option<Vec<_>>>()?;
                    env.insert(b.id, apply(op, &a).ok()?);
                }
                _ => return None,
            }
        }
        match cond.as_ref().map(|c| get(&env, c)) {
            None | Some(Some(Lit::Bool(true))) => carry = yields.iter().map(|y| get(&env, y)).collect::<Option<_>>()?,
            Some(Some(Lit::Bool(false))) => break,
            Some(_) => return None,
        }
    }
    carry.iter().all(Lit::finite).then_some(carry)
}

/// Constant folding and propagation, algebra, conversions, static branches.
pub(crate) fn simplify(p: &mut Program, t: &Target, o: &Options, r: &mut Report) -> Res<bool> {
    debug_assert!(o.level >= OptLevel::O1);
    let mut s = Simplify { facts: Facts::of(p, t), options: o, report: r, moved: HashMap::new(), loops: HashMap::new(), changed: false };
    for i in 0..p.bindings.len() {
        // Operands first, so that a chain collapses in one run.
        p.bindings[i].rhs.visit(&mut |_, x| {
            if let Slot::Atom(a) = x {
                s.resolve(a);
            }
        });
        if !computed(&p.bindings[i]) {
            continue;
        }
        match p.bindings[i].rhs.clone() {
            Rhs::Prim(..) => s.prim(p, i),
            Rhs::Const(l) => s.replace(p, i, "propagate-constant", Atom::Lit(l, None), &[]),
            x @ Rhs::Region { .. } => {
                if let Some(v) = run(&x) {
                    s.loops.insert(i, v);
                }
            }
            Rhs::Project(v, k) => s.project(p, i, v, k),
            _ => {}
        }
    }
    // Mutually recursive definitions can read a value before its place in the list.
    p.visit(&mut |_, x| {
        if let Slot::Atom(a) = x {
            s.resolve(a);
        }
    });
    Ok(s.changed)
}

/// Removes computed values that no output, operator, state cell or effect needs.
pub(crate) fn eliminate(p: &mut Program, t: &Target, o: &Options, r: &mut Report) -> Res<bool> {
    let n = p.bindings.len();
    let mut read = vec![false; n];
    let mut roots: Vec<bool> = p.bindings.iter().map(|b| !computed(b) || o.protects(&b.path)).collect();
    p.visit(&mut |k, s| {
        if let Some(v) = s.id().filter(|v| *v < n) {
            read[v] = true;
            roots[v] |= matches!(k, UseKind::State | UseKind::Public);
        }
    });
    for b in &p.bindings {
        if !read[b.id] {
            let why = match &b.rhs {
                _ if computed(b) && o.protects(&b.path) => "it has a manual override",
                Rhs::Native(_) => "an operator written in the program stays, connected or not",
                Rhs::Foreign { .. } => "foreign code may have effects",
                Rhs::Lag { .. } => "it owns a state cell",
                Rhs::Prim(..) if !b.effects.is_empty() => "it reads the clock",
                _ => continue,
            };
            r.skip(&b.path, "dead-value", why);
        }
    }
    let edges: Vec<(usize, usize)> = dependencies(p, t).iter().map(|d| (d.from, d.to)).collect();
    let Some(live) = live_set(n, &edges, &roots) else { return Ok(false) };
    if live.iter().all(|l| *l) {
        return Ok(false);
    }
    for b in p.bindings.iter_mut().filter(|b| !live[b.id]) {
        let reason = match r.moved.get(&b.path) {
            Some((rule, Moved::To(to))) => format!("{rule}: readers use {to}"),
            Some((rule, Moved::Literal(l))) => format!("{rule}: the value is always {l}"),
            None => "dead-value: pure, and nothing that stays reads it".into(),
        };
        r.eliminated.push(Eliminated { id: b.path.clone(), kind: "value", reason, span: b.origin.span.clone() });
        retire(&mut b.rhs, r);
        r.removed.push(b.clone());
    }
    p.retain(&live);
    Ok(true)
}
