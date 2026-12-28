//! Leaves only operators, wires and references that the compiler accepts and that keep their meaning.
use super::order::{components, cyclic, reaches};
use super::{Importer, Input, OPAQUE, Op, Par, Place, plain_path};
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::contracts::uses;
use tdc_ir::flow::{Flow, Need, Uses};
use tdc_ir::graph::{UNDER, folder_of};
use tdc_schema::resolve::{Fit, Wires};
use tdc_schema::schema::ParKind;
use tdc_types::types::FAMILIES;

const CLOSES: &str = "the reference closes a cycle that no adapter marks as delayed";

impl<'a> Importer<'a> {
    /// Reason why the wires of an operator cannot be written so that they compile and stay unchanged.
    fn wire_problem(&self, op: &Op) -> Option<String> {
        if op.trouble.is_some() {
            return op.trouble.clone();
        }
        // A component of the program gets its connectors from what stands in it.
        let takes = self.target.takes(&op.object.class).filter(|k| k.certain && !op.open);
        let (filled, slots) = (op.wires.len(), op.wires.iter().map(|w| w.slot + 1).max().unwrap_or(0));
        match takes.and_then(|k| k.wires(filled, slots)) {
            Some(Wires::Few(least)) => Some(format!("{} needs at least {least} wire(s), found {filled}", op.object.class)),
            Some(Wires::Many(most)) => Some(format!("{} accepts at most {most} wires, and input {} is filled", op.object.class, slots - 1)),
            None => op.wires.iter().find_map(|w| self.input_problem(op, w)),
        }
    }

    fn input_problem(&self, op: &Op, Input { slot, id, out }: &Input) -> Option<String> {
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
        let outputs = class.and_then(|c| self.target.outputs(c)).map_or(u64::from(u32::MAX), u64::from);
        if *out >= outputs {
            return Some(format!("input {slot} reads output {out}, which the operator does not have"));
        }
        let got = class.and_then(|c| self.target.outlet(c, *out as usize))?;
        let of = &op.object.class;
        let want = if op.open { self.target.inlet(of, *slot) } else { self.target.input_family(of, *slot) }?;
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
        let edges = self.within_frame();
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
                let ParKind::Ref(wanted) = self.kind(o.object, k) else { continue };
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

    /// A reference that the source cannot have stays as it is, an expression becomes a text where the policy allows that.
    fn demote(&mut self, i: usize, param: &str, why: &str) {
        let name = self.ops[i].object.name.clone();
        if let Par::Expression { raw, .. } | Par::Bind { raw, .. } = &self.ops[i].params[param]
            && let Some(p) = self.untouched(&raw.clone())
        {
            self.note(format!("{name}.{param}: {why}; {OPAQUE}"));
            self.ops[i].params.insert(param.into(), p);
            return;
        }
        self.ops[i].params.insert(param.into(), Par::Keep);
        self.keep(&name, param, why);
    }

    /// Leaves only references that type-check and that do not close a cycle within one frame.
    pub(super) fn settle_references(&mut self) -> bool {
        let all = self.ops.iter().enumerate().flat_map(|(i, o)| o.refs().map(move |(k, ids)| (i, k.clone(), ids.to_vec())));
        let refs: Vec<(usize, String, Vec<String>)> = all.collect();
        let mut now = self.within_frame();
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
        while let Some((i, k)) = self.closing_reference() {
            self.demote(i, &k, CLOSES);
        }
        while let Some((i, k)) = self.unsupported_in_rec() {
            self.demote(i, &k, "a `rec` form cannot express this reference");
        }
        // Without a reference that could stay as it is, the component stays closed.
        let edges = self.edges();
        let rings: Vec<usize> =
            components(&edges).into_iter().filter(|c| cyclic(c, &edges)).flatten().filter(|i| self.ops[*i].open).collect();
        let why = "it stands in a loop of wires, and `rec` holds only operators";
        self.learned.closed.extend(rings.iter().map(|i| (self.ops[*i].object.name.clone(), why.to_string())));
        rings.is_empty()
    }

    /// The last reference on a circle of values, as the compiler sees it.
    fn closing_reference(&self) -> Option<(usize, String)> {
        let path = Flow::of(&self.uses_of_all(), self.target).cycle()?;
        let named = path.into_iter().filter_map(|(i, k)| Some((i, k?)));
        let mine = named.filter(|(i, k)| self.ops[*i].refs().any(|r| r.0 == k));
        mine.max().map(|(i, k)| (i, k.to_string()))
    }

    /// What every operator needs, for the same check that the compiler makes.
    fn uses_of_all(&self) -> Vec<Uses<'_>> {
        let mut all = vec![];
        for o in &self.ops {
            let class = o.object.class.as_str();
            let late = self.target.delays_wires(class);
            let data = o.wires.iter().filter_map(|w| Some(Need::Data { from: self.place_index(&w.id)?, late })).collect();
            let params = o.params.iter().map(|(k, p)| (k.as_str(), self.needs(p, self.target.delays(class, k))));
            all.push(Uses { class, data, params: params.filter(|p| !p.1.is_empty()).collect() });
        }
        all
    }

    fn needs<'p>(&'p self, p: &'p Par, late: bool) -> Vec<Need<'p>> {
        match p {
            Par::Ref { ids, .. } => ids.iter().filter_map(|id| Some(Need::Named { it: self.place_index(id)?, late })).collect(),
            Par::Bind { id, param, .. } => self.place_index(id).map(|of| Need::Value { of, param }).into_iter().collect(),
            Par::Control { of, param, .. } => self.index.get(of.as_str()).map(|of| Need::Value { of: *of, param }).into_iter().collect(),
            Par::Expression { body, keys, ids, .. } => {
                let one = |(key, id): (&String, &String)| {
                    let (of, mut read, mut whole) = (self.place_index(id)?, vec![], false);
                    uses(body, key, &mut read, &mut whole);
                    let values = read.into_iter().map(move |param| Need::Value { of, param });
                    Some(values.chain(whole.then_some(Need::Data { from: of, late: false })))
                };
                keys.iter().zip(ids).filter_map(one).flatten().collect()
            }
            _ => vec![],
        }
    }

    /// Whether the parameter takes operators of some classes only. An expression names any operator.
    fn needs_fit(&self, i: usize, k: &str) -> bool {
        matches!(self.ops[i].params[k], Par::Ref { .. })
    }

    fn fit(&self, class: &str, k: &str, source: &str) -> Fit {
        if k == UNDER { self.target.stands_under(class, Some(source)) } else { self.target.fit(class, k, source) }
    }

    /// The dependency within one frame that a reference adds to those there are, or why the source cannot have it.
    fn check_reference(&self, i: usize, k: &str, id: &str, now: &[BTreeSet<usize>]) -> Result<Option<(usize, usize)>, &'static str> {
        let (class, from) = match self.place(id) {
            Place::Sibling(j) => (Some(self.ops[j].object.class.as_str()), Some(j)),
            Place::External(_, Some(c)) => (Some(c), None),
            Place::External(n, None) => (self.externals.get(n).map(String::as_str), None),
            Place::Lost(_) => return Err("an operator that it names stays in the overlay"),
        };
        if self.needs_fit(i, k) && self.fit(&self.ops[i].object.class, k, class.unwrap_or("OP")) == Fit::No {
            return Err("an operator that it names is not known to have the declared type");
        }
        let Some(j) = from else { return Ok(None) };
        if j == i && self.ops[j].open {
            return Err("a component cannot name itself in its own parameters");
        }
        if k == UNDER && folder_of(&self.ops[i].object.name) != folder_of(&self.ops[j].object.name) {
            return Err("the component above stands in another network");
        }
        if self.holds(i, j) {
            return Err("a parameter of a component cannot name an operator in it");
        }
        let edge = if self.target.delays(&self.ops[i].object.class, k) { None } else { self.meet(j, i) };
        // The source writes a component as one value, so nothing in it can need something that needs the component.
        let boxed = |(from, to)| {
            reaches(now, to, from) && (0..self.ops.len()).any(|x| self.ops[x].open && reaches(now, to, x) && reaches(now, x, from))
        };
        if edge.is_some_and(boxed) {
            return Err(CLOSES);
        }
        Ok(edge)
    }

    fn unsupported_in_rec(&self) -> Option<(usize, String)> {
        let edges = self.edges();
        for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
            // `rec` binds operators, not components.
            if c.iter().any(|i| self.ops[*i].open) {
                return self.reference_within(c, true).or_else(|| self.reference_within(c, false));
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
            let (k, _) =
                o.refs().find(|(k, ids)| (!delayed || self.target.delays(&o.object.class, k)) && ids.iter().any(|id| inside(i, id)))?;
            Some((i, k.clone()))
        })
    }

    /// Whether a reference from the cycle `c` to its member `j` needs more than the family of it.
    pub(super) fn needs_class(&self, c: &[usize], j: usize) -> bool {
        let family = &self.ops[j].class.family;
        let special = |i: usize, k: &str, ids: &[String]| {
            self.needs_fit(i, k)
                && ids.iter().any(|id| self.place_index(id) == Some(j))
                && self.fit(&self.ops[i].object.class, k, family) != Fit::Yes
        };
        c.iter().any(|i| self.ops[*i].refs().any(|(k, ids)| special(*i, k, ids)))
    }
}
