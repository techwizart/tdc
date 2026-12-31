//! The end of elaboration: follows forward names, gives every value its final path and dense number, and builds the program.
use super::{Elab, Label, MISPLACED, V};
use serde_json::json;
use std::collections::HashMap;
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::scalar::Lit;
use tdc_types::types::Gid;

impl Elab<'_> {
    pub(crate) fn resolve(&self, mut v: VId, mut out: u32) -> (VId, u32) {
        for _ in 0..=self.forwards.len() {
            match self.forwards.get(&v) {
                Some(V::Dyn(t)) => v = *t,
                Some(V::Port(t, o)) => (v, out) = (*t, *o),
                _ => break,
            }
        }
        (v, out)
    }

    pub(super) fn output(&self, v: &V) -> Res<Out> {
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
            V::Direct(_) => return Err(Diagnostic::error("E210", MISPLACED.0).fix(MISPLACED.1, None)),
            _ => return Err(Diagnostic::error("E210", "this value cannot be a patch output")),
        })
    }

    pub(super) fn finish(mut self, patch: &Gid, outs: Vec<(String, V)>) -> Res<(Program, Vec<Diagnostic>)> {
        let mut outputs = vec![];
        for (k, v) in &outs {
            outputs.push((k.clone(), self.output(v)?));
        }
        let mut bindings = std::mem::take(&mut self.bindings);
        bindings.retain(|b| !matches!(b.rhs, Rhs::Forward));
        self.name(&mut bindings);
        // Dense identifiers: index in the top-level list, region-local values after them.
        let index: HashMap<VId, VId> = bindings.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
        let mut p = Program {
            independent: std::mem::take(&mut self.independent),
            components: std::mem::take(&mut self.components),
            module: patch.module.clone(),
            patch: patch.name.text.clone(),
            bindings,
            states: std::mem::take(&mut self.states),
            outputs,
            steps: self.steps,
        };
        p.visit(&mut |_, s| match s {
            Slot::Atom(Atom::Val(v)) | Slot::Id(v) => *v = self.resolve(*v, 0).0,
            Slot::Port(p) => (p.node, p.out) = self.resolve(p.node, p.out),
            Slot::Atom(Atom::Lit(..)) => {}
        });
        p.renumber(&|v| index[&v]);
        unique_paths(&p)?;
        Ok((p, self.warnings))
    }

    /// Final paths: qualifies a role only when siblings share it or a collection key is involved.
    fn name(&self, bindings: &mut [Binding]) {
        let mut count: HashMap<(&str, &str), usize> = HashMap::new();
        for l in self.labels.values() {
            if let Label::Role { base, role, .. } = l {
                *count.entry((base, role)).or_default() += 1;
            }
        }
        let path = |id: &VId| match &self.labels[id] {
            Label::Exact(p) => p.clone(),
            Label::Role { base, role, pos, keyed } if *keyed || count[&(&**base, &**role)] > 1 => format!("{base}/{role}@{pos}"),
            Label::Role { base, role, .. } => format!("{base}/{role}"),
        };
        for b in bindings {
            b.path = path(&b.id);
            if let Rhs::Region { body, .. } = &mut b.rhs {
                body.iter_mut().for_each(|x| x.path = path(&x.id));
            }
        }
    }
}

fn unique_paths(p: &Program) -> Res<()> {
    let mut seen: HashMap<&str, &Binding> = HashMap::new();
    for b in &p.bindings {
        if let Some(a) = seen.insert(&b.path, b) {
            let m = format!("two values share the path `{}`; name them with `let` or iterate with a keyed `for`", b.path);
            return Err(Diagnostic::error("E223", m).at(&b.origin.span).label(&a.origin.span, "first use").path(&b.path));
        }
    }
    Ok(())
}
