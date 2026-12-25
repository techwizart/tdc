//! Leaves only operators, wires and references that the compiler accepts and that keep their meaning.
use super::order::{components, cyclic, reaches};
use super::{Importer, Input, Op, Par, Place, plain_path};
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::resolve::Fit;
use tdc_schema::schema::ParKind;
use tdc_types::types::FAMILIES;

/// The graph check stores slot numbers in one byte and reserves the last value.
const MAX_SLOT: usize = 254;

impl<'a> Importer<'a> {
    /// Reason why the wires of an operator cannot be written so that they compile and stay unchanged.
    fn wire_problem(&self, op: &Op) -> Option<String> {
        if op.trouble.is_some() {
            return op.trouble.clone();
        }
        let filled = op.wires.len();
        if let Some(c) = op.contract
            && filled < c.min_inputs as usize
        {
            return Some(format!("the adapter requires {} wire(s), found {filled}", c.min_inputs));
        }
        op.wires.iter().find_map(|w| self.input_problem(op, w))
    }

    fn input_problem(&self, op: &Op, Input { slot, id, out }: &Input) -> Option<String> {
        if *slot > MAX_SLOT || op.contract.and_then(|c| c.max_inputs).is_some_and(|m| *slot >= m as usize) {
            return Some(format!("input {slot} is outside the slots that the compiler accepts"));
        }
        let class = match self.place(id) {
            Place::Lost(n) => return Some(format!("input {slot} reads {n}, which stays in the overlay")),
            Place::External(n, _) if !plain_path(n) => {
                return Some(format!("input {slot} reads {n:?}, which is not a plain operator path"));
            }
            Place::External(n, None) if *out > 0 => {
                return Some(format!("input {slot} reads output {out} of {n}, whose class is unknown"));
            }
            Place::External(_, c) => c,
            Place::Sibling(i) => Some(self.ops[i].object.class.as_str()),
        };
        let outputs = class.and_then(|c| self.target.adapters.classes.get(c)).map(|c| c.outputs as u64);
        if *out > u32::MAX as u64 || outputs.is_some_and(|n| *out >= n) {
            return Some(format!("input {slot} reads output {out}, which the adapter does not describe"));
        }
        let got = class.and_then(|c| self.target.outlet(c, *out as usize))?;
        let want = self.target.inlet(&op.object.class, *slot).or(op.contract.and_then(|c| c.input_family.as_deref()))?;
        (got != want).then(|| format!("input {slot} joins {got} to {want}"))
    }

    fn remove(&mut self, why: Vec<Option<String>>) {
        for (i, w) in why.iter().enumerate() {
            if let Some(w) = w {
                let o = self.ops[i].object;
                self.leave_out(&o.name, w);
            }
        }
        let mut why = why.into_iter();
        self.ops.retain(|_| why.next().flatten().is_none());
        self.reindex();
    }

    /// Removing one operator can make another one inexpressible, so this runs until nothing changes. False if a component turned out to be one
    /// that cannot be taken apart, which starts the import again.
    pub(super) fn drop_unsupported_wires(&mut self) -> bool {
        loop {
            let mut why: Vec<Option<String>> = self.ops.iter().map(|o| self.wire_problem(o)).collect();
            if why.iter().all(Option::is_none) {
                why = self.wire_cycles();
            }
            if why.iter().all(Option::is_none) {
                return true;
            }
            let open = self.ops.iter().zip(&why).filter(|(o, _)| o.open);
            let closed: Vec<_> = open.filter_map(|(o, w)| Some((o.object.name.clone(), w.clone()?))).collect();
            if !closed.is_empty() {
                self.learned.closed.extend(closed);
                return false;
            }
            self.remove(why);
        }
    }

    /// Reason per operator whose wires form a cycle. Components in the cycle bear it alone, because without them there may be none.
    fn wire_cycles(&self) -> Vec<Option<String>> {
        let mut why = vec![None; self.ops.len()];
        let edges = self.edges(|_, _| false);
        for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
            let boxes = c.iter().any(|i| self.ops[*i].open);
            let reason = match boxes {
                true => "operators in it and around it need each other within one frame",
                false => "its wires form a cycle within one frame",
            };
            for i in c.iter().filter(|i| !boxes || self.ops[**i].open) {
                why[*i] = Some(reason.into());
            }
        }
        why
    }

    /// One external name has one type. Wires decide first because a reference can still be kept as observed.
    pub(super) fn type_externals(&mut self) {
        let mut types = self.types_from_wires();
        self.add_types_from_references(&mut types);
        self.externals = types;
    }

    fn types_from_wires(&self) -> BTreeMap<String, String> {
        let mut types = BTreeMap::new();
        let mut wanted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for o in &self.ops {
            for w in &o.wires {
                match self.place(&w.id) {
                    Place::External(n, Some(c)) => drop(types.insert(n.into(), format!("td/{c}"))),
                    Place::External(n, None) => wanted.entry(n).or_default().extend(o.contract.and_then(|c| c.input_family.as_deref())),
                    _ => {}
                }
            }
        }
        for (n, families) in wanted {
            // A wire without a declared family leaves the choice to a reference.
            let Some(one) = families.first() else { continue };
            types.insert(n.into(), if families.len() == 1 { one.to_string() } else { "OP".into() });
        }
        types
    }

    fn add_types_from_references(&self, types: &mut BTreeMap<String, String>) {
        for o in &self.ops {
            for (k, ids) in o.refs() {
                let ParKind::Ref(wanted) = self.target.kind(&o.object.class, k) else { continue };
                // A parameter that takes several families says nothing about the one at hand.
                let family = wanted.first().filter(|f| wanted.len() == 1 && FAMILIES.contains(&f.as_str()));
                for id in ids {
                    let Place::External(n, class) = self.place(id) else { continue };
                    if let Some(c) = class {
                        types.insert(n.into(), format!("td/{c}"));
                    } else if let Some(f) = family {
                        types.entry(n.into()).or_insert_with(|| f.clone());
                    }
                }
            }
        }
    }

    fn demote(&mut self, i: usize, param: &str, why: &str) {
        let name = self.ops[i].object.name.clone();
        self.ops[i].params.insert(param.into(), Par::Keep);
        self.keep(&name, param, why);
    }

    /// Leaves only references that type-check and that do not close a cycle within one frame.
    pub(super) fn settle_references(&mut self) {
        let all = self.ops.iter().enumerate().flat_map(|(i, o)| o.refs().map(move |(k, ids)| (i, k.clone(), ids.to_vec())));
        let refs: Vec<(usize, String, Vec<String>)> = all.collect();
        let mut now = self.edges(|_, _| false);
        for (i, k, ids) in &refs {
            for id in ids {
                match self.check_reference(*i, k, id, &now) {
                    Ok(Some((from, to))) => drop(now[from].insert(to)),
                    Ok(None) => {}
                    Err(why) => {
                        self.demote(*i, k, why);
                        break;
                    }
                }
            }
        }
        // `rec` binds outputs by family, so uses that need the concrete class are not available there.
        while let Some((i, k)) = self.unsupported_in_rec() {
            self.demote(i, &k, "a `rec` form cannot express this reference");
        }
    }

    /// The dependency within one frame that a reference adds to those there are, or why the source cannot have it.
    fn check_reference(&self, i: usize, k: &str, id: &str, now: &[BTreeSet<usize>]) -> Result<Option<(usize, usize)>, &'static str> {
        let (class, from) = match self.place(id) {
            Place::Sibling(j) => (Some(self.ops[j].object.class.as_str()), Some(j)),
            Place::External(_, Some(c)) => (Some(c), None),
            Place::External(n, None) => (self.externals.get(n).map(String::as_str), None),
            Place::Lost(_) => return Err("an operator that it names stays in the overlay"),
        };
        if self.target.fit(&self.ops[i].object.class, k, class.unwrap_or("OP")) == Fit::No {
            return Err("an operator that it names is not known to have the declared type");
        }
        let Some(j) = from else { return Ok(None) };
        if j == i && self.ops[j].open {
            return Err("a component cannot name itself in its own parameters");
        }
        if self.holds(i, j) {
            return Err("a parameter of a component cannot name an operator in it");
        }
        let edge = if self.ops[i].delays(k) { None } else { self.meet(j, i) };
        if edge.is_some_and(|(from, to)| reaches(now, to, from)) {
            return Err("the reference closes a cycle that no adapter marks as delayed");
        }
        Ok(edge)
    }

    fn unsupported_in_rec(&self) -> Option<(usize, String)> {
        let edges = self.edges(|_, _| true);
        for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
            // `rec` binds operators, not components.
            if c.iter().any(|i| self.ops[*i].open) {
                return self.reference_within(c, true).or_else(|| self.reference_within(c, false));
            }
            if let Some(found) = self.special_use_in(c) {
                return Some(found);
            }
        }
        None
    }

    /// The first reference that is a part of the cycle `c`, among all or only among those that the adapter marks as delayed.
    fn reference_within(&self, c: &[usize], delayed: bool) -> Option<(usize, String)> {
        let inside = |i: usize, id: &str| {
            let ends = self.place_index(id).and_then(|j| self.meet(j, i));
            ends.is_some_and(|(a, b)| c.contains(&a) && c.contains(&b))
        };
        self.ops.iter().enumerate().find_map(|(i, o)| {
            let (k, _) = o.refs().find(|(k, ids)| (!delayed || o.delays(k)) && ids.iter().any(|id| inside(i, id)))?;
            Some((i, k.clone()))
        })
    }

    /// A reference to a member of the cycle `c` that needs more than its family, or one that opens the cycle if a wire needs more.
    fn special_use_in(&self, c: &[usize]) -> Option<(usize, String)> {
        let member = |id: &str| self.place_index(id).filter(|j| c.contains(j));
        for (i, o) in self.ops.iter().enumerate() {
            let general = |k: &str, j: usize| self.target.fit(&o.object.class, k, &self.ops[j].class.family) == Fit::No;
            if let Some((k, _)) = o.refs().find(|(k, ids)| ids.iter().filter_map(|id| member(id)).any(|j| general(k, j))) {
                return Some((i, k.clone()));
            }
        }
        if !self.ops.iter().any(|o| o.wires.iter().any(|w| w.out > 0 && member(&w.id).is_some())) {
            return None;
        }
        // Opening the cycle keeps the wire, which has no other form.
        c.iter().find_map(|i| {
            let (k, _) = self.ops[*i].refs().find(|(_, ids)| ids.iter().any(|id| member(id).is_some()))?;
            Some((*i, k.clone()))
        })
    }
}
