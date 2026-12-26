//! Passes over the operators that lowering generated: combine two in a row, and share equal ones.
//!
//! They work on the native graph, after the logical passes, for two reasons. What fits into one operator is a fact
//! about the target, not about the program. And sharing must come after combining: `x*2` read by two different
//! sums would otherwise stay alone where each sum could have absorbed its own copy.
//!
//! Legality never looks at the value of a parameter, so turning a knob never changes the shape of the network.
use crate::report::{Eliminated, Report};
use crate::{Options, logical};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::{Driver, Graph, Node, Optimized, OriginMap};
use tdc_ir::ir::Program;
use tdc_ir::kernel::fuse::{Fold, Steps, fuse};
use tdc_ir::kernel::share::{Candidate, share};
use tdc_schema::canon::Interner;
use tdc_schema::rules::{Choice, Model};
use tdc_schema::schema::Target;

const FUSE: &str = "fuse-operators";
const SUBTRACT: &str = "negate-and-offset";
const SHARE: &str = "common-subexpression";

/// How other operators use one operator.
#[derive(Clone, Copy, Default)]
struct Readers {
    wires: usize,
    /// Parameters that follow its first channel.
    follow: usize,
    /// It cannot be replaced by an equal operator, with the reason.
    needs: Option<&'static str>,
}

impl Readers {
    fn only_one_wire(&self) -> bool {
        self.wires == 1 && self.follow == 0 && self.needs.is_none()
    }
}

/// Function that a menu value selects.
fn word<'c>(c: &'c Choice, value: &Value) -> Option<&'c str> {
    c.values.get(value.as_str()?).map(String::as_str)
}

pub(crate) struct Native<'a> {
    pub g: &'a mut Graph,
    pub m: &'a mut OriginMap,
    pub t: &'a Target,
    pub o: &'a Options,
    pub r: &'a mut Report,
    pub out: Optimized,
    /// Type of every value that the compiler computes, by path. Operand constants are not in this list.
    types: BTreeMap<String, String>,
}

impl<'a> Native<'a> {
    pub(crate) fn new(p: &Program, g: &'a mut Graph, m: &'a mut OriginMap, t: &'a Target, o: &'a Options, r: &'a mut Report) -> Native<'a> {
        let types = p.bindings.iter().filter(|b| logical::computed(b)).map(|b| (b.path.clone(), b.ty.to_string())).collect();
        Native { g, m, t, o, r, out: Optimized::default(), types }
    }

    /// Sharing can leave an operator with a single reader, which then may absorb it, so both passes repeat.
    pub(crate) fn run(&mut self) {
        let mut open = BTreeSet::new();
        loop {
            open.clear();
            let combined = self.combine(&mut open);
            if !self.share(&mut open) && !combined {
                break;
            }
        }
        self.r.skipped.extend(open);
        // A place may have moved on after it was recorded.
        let ids: Vec<String> = self.out.moved.keys().cloned().collect();
        for id in ids {
            let mut at = self.out.moved[&id].clone();
            while let Some(next) = self.out.moved.get(&at) {
                at = next.clone();
            }
            self.out.moved.insert(id, at);
        }
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.g.nodes.iter().position(|n| n.id == id)
    }

    fn readers(&self) -> BTreeMap<String, Readers> {
        let mut m: BTreeMap<String, Readers> = BTreeMap::new();
        for n in &self.g.nodes {
            n.inputs.iter().flatten().for_each(|w| {
                let r = m.entry(w.src.clone()).or_default();
                r.wires += 1;
                if w.out != 0 {
                    r.needs = Some("one of its other outputs is used");
                }
            });
            for d in n.params.values() {
                match d.follows() {
                    Some(s) => m.entry(s.into()).or_default().follow += 1,
                    None => d.sources().iter().for_each(|s| m.entry(s.to_string()).or_default().needs = Some("it is referenced by name")),
                }
            }
            n.after.iter().for_each(|s| m.entry(s.clone()).or_default().needs = Some("another operator waits for it"));
        }
        for w in self.g.outputs.iter().flat_map(|o| &o.1) {
            m.entry(w.src.clone()).or_default().needs = Some("it is an output of the patch");
        }
        m
    }

    /// The compiler built it, and nothing but its parameters and inputs decides its value.
    fn pure(&self, n: &Node) -> Option<&'a Model> {
        let k = self.t.adapters.classes.get(&n.class)?;
        let plain = n.state_id.is_none() && n.effects.is_empty() && n.content.is_none() && n.after.is_empty();
        let known = !k.stateful && k.effects.is_empty() && k.delayed_params.is_empty() && k.outputs == 1;
        let constant = n.params.values().all(|d| matches!(d, Driver::Constant { .. }));
        let own = self.g.generated.contains(&n.id) && (self.types.contains_key(&n.id) || self.operand(&n.id).is_some());
        k.model.as_ref().filter(|_| plain && known && constant && own)
    }

    /// The value that an operand constant was made for.
    fn operand<'b>(&self, id: &'b str) -> Option<&'b str> {
        let (value, last) = id.rsplit_once('/')?;
        let n = last.strip_prefix("const")?;
        (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && self.types.contains_key(value)).then_some(value)
    }

    /// A person touched the operator, so its value is not what the program says.
    fn touched(&self, id: &str) -> bool {
        self.valued(id) || self.o.fixed.contains(id)
    }

    fn valued(&self, id: &str) -> bool {
        self.o.protected.contains(id) && !self.o.named.contains(id)
    }

    /// Both were one operator when the network was confirmed. Edits made since then refer to that operator.
    fn already(&self, inner: &str, outer: &str) -> bool {
        self.o.merged.get(inner).is_some_and(|o| o == outer)
    }

    fn steps(n: &Node, m: &Model) -> Option<Steps> {
        let Model::Combine { pre, fold, gain, offset, .. } = m else { return None };
        let mut s = Steps { sign: false, fold: Fold::None, linear: 0 };
        for (k, d) in &n.params {
            let Driver::Constant { value } = d else { return None };
            if let Some(c) = pre.as_ref().filter(|c| c.param == *k) {
                s.sign = matches!(word(c, value)?, "negate" | "absolute").then_some(true)?;
            } else if let Some(c) = fold.as_ref().filter(|c| c.param == *k) {
                s.fold = if matches!(word(c, value)?, "min" | "max") { Fold::Exact } else { Fold::Rounding };
            } else if gain.as_ref() == Some(k) || offset.as_ref() == Some(k) {
                s.linear += 1;
            } else {
                return None;
            }
        }
        (n.inputs.iter().all(Option::is_some) && (n.inputs.len() == 1) == (s.fold == Fold::None)).then_some(s)
    }

    // ---- combining

    fn combine(&mut self, open: &mut BTreeSet<crate::Skipped>) -> bool {
        let mut changed = false;
        let ids: Vec<String> = self.g.nodes.iter().map(|n| n.id.clone()).collect();
        // Combining removes a reader and its only source together, so the counts of all others stay right.
        let readers = self.readers();
        for id in ids {
            changed |= self.negate(&id, &readers, open);
            while self.absorb(&id, &readers, open) {
                changed = true;
            }
        }
        changed
    }

    /// Why the pair cannot become one operator, apart from arithmetic.
    fn refuse(&self, inner: &str, outer: &str, readers: &BTreeMap<String, Readers>) -> Option<String> {
        let r = readers.get(inner).copied().unwrap_or_default();
        if let Some(why) = r.needs {
            return Some(format!("{inner}: {why}"));
        }
        if !r.only_one_wire() {
            return Some(format!("{inner} has {} readers", r.wires + r.follow));
        }
        if self.already(inner, outer) {
            return None;
        }
        let edited = self.touched(inner) || self.o.named.contains(inner) || self.o.fixed.contains(outer);
        edited.then(|| "an operator was changed by hand, or it is not known what the host set on it".into())
    }

    /// `k - x` becomes `-x + k`: the same rounding of the same exact sum, without an operator for the constant.
    fn negate(&mut self, id: &str, readers: &BTreeMap<String, Readers>, open: &mut BTreeSet<crate::Skipped>) -> bool {
        let Some(i) = self.index(id) else { return false };
        let n = &self.g.nodes[i];
        let Some(Model::Combine { pre: Some(pre), fold: Some(fold), offset: Some(offset), .. }) = self.pure(n) else { return false };
        let subtracts = matches!(n.params.get(&fold.param), Some(Driver::Constant { value: Value::String(w) }) if fold.values.get(w).is_some_and(|f| f == "-"));
        let (true, 1, [Some(k), Some(x)]) = (subtracts, n.params.len(), &n.inputs[..]) else { return false };
        let (k, x) = (k.clone(), x.clone());
        let Some(c) = self.index(&k.src).filter(|_| k.src != x.src) else { return false };
        let Some(Model::Constant { value }) = self.pure(&self.g.nodes[c]) else { return false };
        let Some(Driver::Constant { value: amount }) = self.g.nodes[c].params.get(value).cloned() else { return false };
        let Some(word) = pre.values.iter().find(|w| w.1 == "negate").map(|w| w.0.clone()) else { return false };
        let hand = self.valued(id) && !self.already(&k.src, id);
        if let Some(why) = hand
            .then(|| "an operator was changed by hand, or it is not known what the host set on it".into())
            .or_else(|| self.refuse(&k.src, id, readers))
        {
            open.insert(crate::Skipped { id: id.into(), rule: SUBTRACT, reason: why });
            return false;
        }
        let from = format!("par.{value}");
        let to = format!("par.{offset}");
        let n = &mut self.g.nodes[i];
        n.params = BTreeMap::from([
            (pre.param.clone(), Driver::Constant { value: json!(word) }),
            (offset.clone(), Driver::Constant { value: amount }),
        ]);
        n.inputs = vec![Some(x)];
        // The menu now says something else than before, so an edit of it has no place in the reference build.
        let fields =
            BTreeMap::from([("in.0".to_string(), (id.to_string(), "in.1".to_string())), (to.clone(), (k.src.clone(), from.clone()))]);
        self.out.fused.insert(id.into(), fields);
        for e in self.m.entries.iter_mut().filter(|e| e.physical == id && e.field.as_deref() == Some(&format!("par.{}", fold.param))) {
            e.field = Some(format!("par.{}", pre.param));
            e.passes.push(format!("optimize.{SUBTRACT}"));
        }
        self.take_over(&k.src, id, SUBTRACT, |f| if f == from { to.clone() } else { f.into() });
        true
    }

    fn absorb(&mut self, id: &str, readers: &BTreeMap<String, Readers>, open: &mut BTreeSet<crate::Skipped>) -> bool {
        let Some(i) = self.index(id) else { return false };
        let n = &self.g.nodes[i];
        let (Some(model), [Some(w)]) = (self.pure(n), &n.inputs[..]) else { return false };
        let Some(j) = self.index(&w.src).filter(|j| *j != i && w.out == 0) else { return false };
        let inner = &self.g.nodes[j];
        if inner.class != n.class || self.pure(inner).is_none() {
            return false;
        }
        let (Some(a), Some(b), Model::Combine { fold_rounds, .. }) = (Self::steps(inner, model), Self::steps(n, model), model) else {
            return false;
        };
        let from = inner.id.clone();
        let why = if !fuse(a, b, *fold_rounds) {
            let two = a.linear > 0 && b.linear > 0 && !b.sign;
            Some(
                if two {
                    "the operator rounds only once, two operators round twice"
                } else {
                    "the operator applies the steps in another order"
                }
                .into(),
            )
        } else {
            self.refuse(&from, id, readers)
        };
        if let Some(reason) = why {
            open.insert(crate::Skipped { id: id.into(), rule: FUSE, reason });
            return false;
        }
        let (params, inputs) = (inner.params.clone(), inner.inputs.clone());
        let mut fields = self.out.fused.remove(id).unwrap_or_default();
        fields.remove("in.0");
        for key in params.keys().map(|k| format!("par.{k}")).chain((0..inputs.len()).map(|k| format!("in.{k}"))) {
            let place = self.out.logical(&from, &key);
            fields.insert(key, place);
        }
        self.out.fused.remove(&from);
        self.out.fused.insert(id.into(), fields);
        let n = &mut self.g.nodes[i];
        n.params.extend(params);
        n.inputs = inputs;
        self.take_over(&from, id, FUSE, str::to_string);
        true
    }

    /// `to` now computes what `from` computed. Its fields keep their origin, so an edit still finds its literal.
    fn take_over(&mut self, from: &str, to: &str, rule: &'static str, field: impl Fn(&str) -> String) {
        for e in self.m.entries.iter_mut().filter(|e| e.physical == from) {
            e.physical = to.into();
            e.field = e.field.as_deref().map(&field);
            e.passes.push(format!("optimize.{rule}"));
        }
        self.gone(from, to, rule);
    }

    fn gone(&mut self, id: &str, to: &str, rule: &'static str) {
        let reason = format!("{rule}: {to} computes it");
        // Entries of the operator were moved already, but one of them still names it.
        let e = self.m.entries.iter().find(|e| e.field.is_none() && e.physical == to && e.passes.last().is_some_and(|p| p.ends_with(rule)));
        if let Some(span) = e.and_then(|e| e.spans.last()).cloned() {
            self.r.eliminated.push(Eliminated { id: id.into(), kind: "operator", reason: reason.clone(), span });
        }
        self.r.apply(rule, id, to.into());
        self.m.eliminated.push((id.into(), reason));
        self.out.moved.insert(id.into(), to.into());
        self.g.nodes.retain(|n| n.id != id);
        self.g.generated.remove(id);
        self.g.unresolved.retain(|u| u.split_once(": ").is_none_or(|x| x.0 != id));
    }

    // ---- sharing

    /// Text that is equal exactly for equal computations. `None`: this operator takes no part.
    fn describe(&self, n: &Node, readers: &BTreeMap<String, Readers>) -> Option<String> {
        self.pure(n)?;
        let ty = self.types.get(&n.id)?;
        let inputs: Vec<Value> = n
            .inputs
            .iter()
            .map(|w| {
                let Some(w) = w else { return Value::Null };
                // An operand constant belongs to this operator, so its value counts, not its name.
                let own = self.index(&w.src).map(|i| &self.g.nodes[i]).filter(|c| {
                    let alone = readers.get(&c.id).is_some_and(Readers::only_one_wire);
                    alone
                        && self.operand(&c.id).is_some()
                        && self.pure(c).is_some()
                        && !self.touched(&c.id)
                        && !self.o.named.contains(&c.id)
                });
                own.map_or_else(|| json!(w), |c| json!({"class": c.class, "params": c.params}))
            })
            .collect();
        // Plain JSON text keeps the sign of zero, which canonical JSON drops.
        Some(json!([n.class, ty, inputs, n.params, tdc_ir::graph::container(&n.id)]).to_string())
    }

    fn share(&mut self, open: &mut BTreeSet<crate::Skipped>) -> bool {
        let readers = self.readers();
        let mut pool = Interner::default();
        let mut order: Vec<(bool, String)> = self.g.nodes.iter().map(|n| (!self.o.existing.contains(&n.id), n.id.clone())).collect();
        order.sort();
        let rank: BTreeMap<&str, u64> = order.iter().enumerate().map(|(i, x)| (x.1.as_str(), i as u64)).collect();
        let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        let mut all = vec![];
        for (i, n) in self.g.nodes.iter().enumerate() {
            let text = self.describe(n, &readers);
            let mut key = text.map_or(0, |t| pool.text(&t));
            if key != 0 {
                groups.entry(key).or_default().push(i);
            }
            if self.touched(&n.id) {
                key = 0;
            }
            let stays = self.o.named.contains(&n.id) || readers.get(&n.id).is_some_and(|r| r.needs.is_some());
            all.push(Candidate { key, stays, rank: rank[n.id.as_str()] });
        }
        let r = share(&all);
        for g in groups.values().filter(|g| g.len() > 1) {
            for i in g.iter().filter(|i| r[**i] == **i && !g.iter().any(|j| j != *i && r[*j] == **i)) {
                let id = &self.g.nodes[*i].id;
                let why = if all[*i].key == 0 {
                    "an operator was changed by hand, or it is not known what the host set on it"
                } else {
                    readers.get(id).and_then(|r| r.needs).unwrap_or("it was renamed by hand")
                };
                open.insert(crate::Skipped { id: id.clone(), rule: SHARE, reason: why.into() });
            }
        }
        let pairs: Vec<(String, String)> =
            r.iter().enumerate().filter(|(i, b)| i != *b).map(|(i, b)| (self.g.nodes[i].id.clone(), self.g.nodes[*b].id.clone())).collect();
        for (from, to) in &pairs {
            self.unite(from, to);
        }
        !pairs.is_empty()
    }

    fn unite(&mut self, from: &str, to: &str) {
        let (Some(a), Some(b)) = (self.index(from), self.index(to)) else { return };
        // Equal operators have equal operand constants in the same places.
        let constants: Vec<(String, String)> = (self.g.nodes[a].inputs.iter().flatten())
            .zip(self.g.nodes[b].inputs.iter().flatten())
            .filter(|(x, y)| x != y)
            .map(|(x, y)| (x.src.clone(), y.src.clone()))
            .collect();
        let name = self.g.nodes[b].name.clone();
        for n in &mut self.g.nodes {
            n.inputs.iter_mut().flatten().filter(|w| w.src == from).for_each(|w| w.src = to.into());
            for d in n.params.values_mut().filter(|d| d.follows() == Some(from)) {
                match d {
                    Driver::Export { source, .. } => *source = to.into(),
                    Driver::Expression { expr, reads, .. } => {
                        let read = tdc_types::types::PyAst::Channel(String::new(), "0".into());
                        *expr = tdc_ir::contracts::render(&read, &|_| tdc_ir::graph::relative(&n.name, &name));
                        *reads = vec![to.into()];
                    }
                    _ => {}
                }
            }
        }
        self.same(from, to);
        for (x, y) in constants {
            self.same(&x, &y);
        }
    }

    /// `from` was equal to `to`. No literal of either can absorb an edit of the operator that is left.
    fn same(&mut self, from: &str, to: &str) {
        for e in self.m.entries.iter_mut().filter(|e| e.physical == from || e.physical == to) {
            e.inverse = None;
            if e.physical == from {
                e.physical = to.into();
                e.passes.push(format!("optimize.{SHARE}"));
            }
        }
        self.out.fused.remove(from);
        let more = self.out.shared.remove(from).unwrap_or_default();
        let list = self.out.shared.entry(to.into()).or_default();
        list.push(from.into());
        list.extend(more);
        list.sort();
        self.gone(from, to, SHARE);
    }
}
