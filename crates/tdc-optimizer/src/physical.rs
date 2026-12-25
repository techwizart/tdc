//! Pass over the native graph, and the provenance of everything that was removed.
use crate::report::{Eliminated, Moved, Report};
use crate::{OptLevel, Options, logical, native, ruleset};
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::{Driver, Graph, Node, Origin, OriginMap, Wire};
use tdc_ir::ir::Program;
use tdc_ir::kernel::live::live_set;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// Removes generated operators that lowering left without a reader, records where every removed value went, and
/// checks the graph again. `p` is the program that `g` was lowered from.
pub fn finish(p: &Program, g: &mut Graph, m: &mut OriginMap, t: &Target, o: &Options, r: &mut Report) -> Res<()> {
    if o.level == OptLevel::O0 {
        return Ok(());
    }
    // A value without a lowering is missing from a blocked graph, so its operands only look unread.
    let start = std::time::Instant::now();
    let mut out = Default::default();
    if g.blockers.is_empty() {
        unread(p, g, m, o, r);
        let before = authored(g);
        let mut n = native::Native::new(p, g, m, t, o, r);
        n.run();
        out = std::mem::take(&mut n.out);
        if before != authored(g) {
            return Err(Diagnostic::error(
                "E470",
                "the optimizer changed an operator or output of the program; build with O0 and report this program",
            ));
        }
    }
    for b in std::mem::take(&mut r.removed) {
        let reason = r.eliminated.iter().find(|e| e.id == b.path).map_or(String::new(), |e| e.reason.clone());
        m.eliminated.push((b.path.clone(), reason));
        let (Some(Moved::To(to)), Some((rule, _))) = (r.place(&b.path), r.moved.get(&b.path)) else { continue };
        // The operator that carries the replacement now also stands for this value.
        let place = m.entries.iter().find(|e| e.field.is_none() && e.logical.contains(&to)).map(|e| e.physical.clone());
        let Some(physical) = place else { continue };
        m.entries.push(Origin {
            physical,
            field: None,
            logical: vec![b.path.clone()],
            spans: vec![b.origin.span.clone()],
            calls: b.calls.clone(),
            macros: b.origin.stack.clone(),
            passes: vec![format!("optimize.{rule}")],
            inverse: None,
        });
    }
    // A literal shared with a removed value has more than one meaning, so an edit cannot go back into it.
    for e in m.entries.iter_mut().filter(|e| e.inverse.is_some()) {
        if e.spans.iter().any(|s| r.retired.contains(s)) {
            e.inverse = None;
        }
    }
    for e in &r.eliminated {
        if !out.moved.contains_key(&e.id) {
            let at = m.entries.iter().find(|x| x.field.is_none() && x.logical.contains(&e.id)).map(|x| x.physical.clone());
            out.moved.insert(e.id.clone(), at.unwrap_or_default());
        }
    }
    r.mapping = out.moved.clone();
    out.ruleset = ruleset(o.level).unwrap_or_default();
    g.optimized = Some(out);
    r.after.count(g);
    r.elapsed += start.elapsed();
    if g.blockers.is_empty() {
        g.check(t)?;
    }
    Ok(())
}

/// Everything that belongs to the author: operators of the program and outputs. A parameter that follows a signal may
/// follow an equal one.
fn authored(g: &Graph) -> (Vec<Node>, Vec<(String, Vec<Wire>)>) {
    let mut nodes = vec![];
    for n in g.nodes.iter().filter(|n| !g.generated.contains(&n.id)) {
        let mut n = n.clone();
        for d in n.params.values_mut().filter(|d| d.follows().is_some()) {
            *d = Driver::KeepObserved;
        }
        for w in n.inputs.iter_mut().flatten().filter(|w| g.generated.contains(&w.src)) {
            w.src = "signal".into();
        }
        nodes.push(n);
    }
    (nodes, g.outputs.clone())
}

/// Lowering gives an operator to every value, also to one that only describes something, such as the shape of an
/// initial state. Such an operator has no reader in the native graph.
fn unread(p: &Program, g: &mut Graph, m: &mut OriginMap, o: &Options, r: &mut Report) {
    let computed: BTreeSet<&str> = p.bindings.iter().filter(|b| logical::computed(b)).map(|b| b.path.as_str()).collect();
    let mut origin: BTreeMap<&str, &Origin> = BTreeMap::new();
    for e in m.entries.iter().filter(|e| e.field.is_none()) {
        origin.entry(&e.physical).or_insert(e);
    }
    let index: BTreeMap<&str, usize> = g.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
    let mut roots: Vec<bool> = g
        .nodes
        .iter()
        .map(|n| {
            let source = origin.get(n.id.as_str()).and_then(|e| e.logical.first());
            // Compared with the exact id here: a constant can be overridden on its own.
            !source.is_some_and(|l| computed.contains(l.as_str())) || o.protected.contains(&n.id) || n.state_id.is_some()
        })
        .collect();
    let mut keep = |id: &str| {
        if let Some(i) = index.get(id) {
            roots[*i] = true;
        }
    };
    g.outputs.iter().flat_map(|x| &x.1).for_each(|w| keep(&w.src));
    let mut edges = vec![];
    for (to, n) in g.nodes.iter().enumerate() {
        let reads = n
            .inputs
            .iter()
            .flatten()
            .map(|w| w.src.as_str())
            .chain(n.params.values().flat_map(|d| d.sources()))
            .chain(n.after.iter().map(String::as_str));
        edges.extend(reads.filter_map(|s| index.get(s)).map(|from| (*from, to)));
    }
    let Some(live) = live_set(g.nodes.len(), &edges, &roots) else { return };
    let dead: BTreeSet<String> = g.nodes.iter().zip(&live).filter(|x| !x.1).map(|x| x.0.id.clone()).collect();
    if dead.is_empty() {
        return;
    }
    for id in &dead {
        let e = origin[id.as_str()];
        let reason = "unread-operator: no operator or output of the native graph reads it".to_string();
        r.eliminated.push(Eliminated { id: id.clone(), kind: "operator", reason: reason.clone(), span: e.spans[0].clone() });
        r.apply("unread-operator", id, "nothing".into());
        m.eliminated.push((id.clone(), reason));
    }
    g.nodes.retain(|n| !dead.contains(&n.id));
    g.generated.retain(|n| !dead.contains(n));
    g.unresolved.retain(|u| !u.split_once(": ").is_some_and(|x| dead.contains(x.0)));
    m.entries.retain(|e| !dead.contains(&e.physical));
}
