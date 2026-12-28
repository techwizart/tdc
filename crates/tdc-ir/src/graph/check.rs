//! Checks of a finished graph: classes, slots, components and time.
use super::{
    CLONE, CONTROLS, Driver, ENTER, EXTERNAL, FLAG, Graph, INITIAL, LEAVE, NAMED, Node, ROOT_NAME, TOX, UNDER, Wire, container, folder_of,
    is_component, is_custom, is_root, valid_path,
};
use crate::flow::{Flow, Need, Place, Uses};
use crate::kernel::slice::{NodeRow, SliceError, UNKNOWN, WireRow, validate_slice};
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

fn family(f: &str) -> u8 {
    tdc_types::types::FAMILIES.iter().position(|x| *x == f).map_or(UNKNOWN, |i| i as u8)
}

/// What the driver of a parameter needs. `at` knows the numbers of the operators.
fn needs<'a>(d: &'a Driver, late: bool, at: &dyn Fn(&str) -> Option<usize>) -> Vec<Need<'a>> {
    let named = |id: &String| at(id).map(|it| Need::Named { it, late });
    match d {
        Driver::Reference { target } => named(target).into_iter().collect(),
        Driver::References { targets } => targets.iter().filter_map(named).collect(),
        Driver::Bind { target, param } => at(target).map(|of| Need::Value { of, param }).into_iter().collect(),
        Driver::Expression { reads, values, .. } => {
            let one = |id: &'a String| match (at(id), values.get(id)) {
                (None, _) => vec![],
                (Some(of), Some(params)) => params.iter().map(|param| Need::Value { of, param }).collect(),
                (Some(from), None) => vec![Need::Data { from, late: false }],
            };
            reads.iter().flat_map(one).collect()
        }
        _ => d.sources().into_iter().filter_map(at).map(|from| Need::Data { from, late: false }).collect(),
    }
}

/// Slots that one row of the kernel can number. It keeps a slot in one byte, and the last value means that nothing is known.
const ROW: usize = 254;

/// What the kernel checks: interned operators and wires, and the operator, slot and source behind every wire.
#[derive(Default)]
struct Slice<'a> {
    index: BTreeMap<&'a str, u32>,
    /// Number of the row for further slots of an operator, by operator and how many full rows come before it.
    further: BTreeMap<(u32, usize), u32>,
    rows: Vec<NodeRow>,
    wires: Vec<WireRow>,
    owners: Vec<(&'a Node, usize, Wire)>,
}

impl<'a> Slice<'a> {
    fn node(&mut self, t: &Target, n: &'a Node) {
        // The kernel compares interned identifiers, so duplicates keep their first number.
        let next = self.index.len() as u32;
        let id = *self.index.entry(n.id.as_str()).or_insert(next);
        // A component of the program gets its connectors from what stands in it, not from its class.
        let own = !is_component(&n.id);
        let most = t.takes(&n.class).filter(|k| own && k.certain).map(|k| k.most);
        let wants = t.adapters.classes.get(&n.class).filter(|_| own).and_then(|k| k.input_family.as_deref());
        // The kernel counts in bytes. What does not fit is no limit there.
        let small = |n: usize| u8::try_from(n).unwrap_or(UNKNOWN);
        self.rows.push(NodeRow {
            id,
            family: family(&n.family),
            input_family: wants.map_or(UNKNOWN, family),
            max_inputs: most.map_or(UNKNOWN, small),
            outputs: t.outputs(&n.class).map_or(UNKNOWN, |n| small(n as usize)),
        });
    }

    /// Something that only gives values, of which nothing but the family is known.
    fn source(&mut self, id: u32, family: u8) {
        self.rows.push(NodeRow { id, family, input_family: UNKNOWN, max_inputs: UNKNOWN, outputs: UNKNOWN });
    }

    /// A number that no operator has.
    fn fresh(&self) -> u32 {
        u32::MAX - 1 - self.rows.len() as u32
    }

    /// The row and its slot for an input. An operator with more inputs than a row can number gets further rows, which have what it has.
    fn place(&mut self, id: u32, slot: usize) -> (u32, u8) {
        let (part, slot) = (slot / ROW, (slot % ROW) as u8);
        if part == 0 {
            return (id, slot);
        }
        if let Some(row) = self.further.get(&(id, part)) {
            return (*row, slot);
        }
        let own = self.rows.iter().find(|r| r.id == id).copied();
        let row = NodeRow { id: self.fresh(), family: UNKNOWN, input_family: UNKNOWN, max_inputs: UNKNOWN, outputs: UNKNOWN };
        // No contract can name a number of inputs that begins only here.
        let max_inputs = own.map_or(UNKNOWN, |o| if o.max_inputs == UNKNOWN { UNKNOWN } else { 0 });
        self.rows.push(NodeRow { input_family: own.map_or(UNKNOWN, |o| o.input_family), max_inputs, ..row });
        self.further.insert((id, part), row.id);
        (row.id, slot)
    }

    fn find(&self, src: &str) -> Option<u32> {
        self.index.get(src.strip_prefix(EXTERNAL).unwrap_or(src)).copied()
    }

    fn family_of(&self, id: u32) -> Option<&'static str> {
        let r = self.rows.iter().find(|r| r.id == id)?;
        tdc_types::types::FAMILIES.get(r.family as usize).copied()
    }

    /// Adds a wire. `from` is its source, if that is a component without operators of the program in it.
    fn wire(&mut self, t: &Target, n: &'a Node, slot: usize, w: Wire, from: Option<&Node>) -> Res<()> {
        let src = self.find(&w.src).unwrap_or(u32::MAX);
        let gives = from.map_or_else(|| self.family_of(src), |s| t.outlet(&s.class, w.out as usize));
        if let (Some(want), Some(got)) = (t.inlet(&n.class, slot), gives)
            && want != got
        {
            return fail("E320", n, format!("input {slot} of {} takes a {want} wire, found {got}", n.class));
        }
        // A component gives at each connector what stands behind it. A file lists that, for others nobody knows it here.
        let known = from.is_some_and(|s| match t.tox(&s.class) {
            Some(x) => (w.out as usize) < x.outputs.len(),
            None => t.outputs(&s.class).is_none_or(|n| w.out < n),
        });
        let (src, src_out) = if known {
            let id = self.fresh();
            self.source(id, gives.map_or(UNKNOWN, family));
            (id, 0)
        } else {
            (src, w.out.min(254) as u8)
        };
        let (dst, slot_in_row) = self.place(self.index[n.id.as_str()], slot);
        self.wires.push(WireRow { src, src_out, dst, slot: slot_in_row });
        self.owners.push((n, slot, w));
        Ok(())
    }

    fn check(&self, nodes: &[Node]) -> Res<()> {
        let (i, why) = match validate_slice(&self.rows, &self.wires) {
            Ok(()) => return Ok(()),
            Err(SliceError::DuplicateId(i)) => return fail("E202", &nodes[i], format!("duplicate identifier {}", nodes[i].id)),
            Err(SliceError::DanglingSource(i)) => (i, "comes from a missing operator"),
            Err(SliceError::DanglingTarget(i)) => (i, "enters a missing operator"),
            Err(SliceError::FamilyMismatch(i)) => (i, "joins incompatible families"),
            Err(SliceError::SlotOutOfRange(i)) => (i, "uses a slot that the operator does not have"),
            Err(SliceError::OutputOutOfRange(i)) => (i, "uses an output that the source does not have"),
            Err(SliceError::SlotOrder(i)) => (i, "repeats or reorders a slot"),
        };
        let (n, slot, w) = &self.owners[i];
        fail("E320", n, format!("wire {} -> {}[{slot}] {why}", w.src, n.id))
    }
}

fn fail<T>(code: &str, n: &Node, m: String) -> Res<T> {
    Err(Diagnostic::error(code, m).path(&n.id))
}

impl Graph {
    /// Checks the whole graph again. Used after lowering, after a merge and after an import.
    pub fn check(&self, t: &Target) -> Res<()> {
        let mut names = BTreeSet::new();
        let mut s = Slice::default();
        for n in &self.nodes {
            self.check_node(t, n, names.insert(&n.name))?;
            s.node(t, n);
        }
        for (i, (name, fam)) in self.externals.iter().enumerate() {
            let id = (self.nodes.len() + i) as u32;
            s.index.insert(name, id);
            s.source(id, if fam == "COMP" { UNKNOWN } else { family(fam) });
        }
        let borders = self.borders(t);
        for n in &self.nodes {
            for (slot, w) in n.inputs.iter().enumerate().filter_map(|(slot, w)| Some((slot, w.as_ref()?))) {
                // A component gives what the operator behind its output gives.
                let inner = borders.get(&(w.src.as_str(), LEAVE, w.out)).map(|i| Wire { src: self.nodes[*i].id.clone(), out: 0 });
                let w = inner.unwrap_or_else(|| w.clone());
                let from = self.node(&w.src).filter(|s| s.family == "COMP");
                // An In operator says what its connector takes.
                if let Some(i) = borders.get(&(n.id.as_str(), ENTER, slot as u32))
                    && let Some(got) =
                        from.map_or_else(|| s.find(&w.src).and_then(|x| s.family_of(x)), |s| t.outlet(&s.class, w.out as usize))
                    && got != self.nodes[*i].family
                {
                    let want = &self.nodes[*i].family;
                    return fail("E320", n, format!("connector {slot} of {} takes a {want} wire, found {got}", n.name));
                }
                s.wire(t, n, slot, w, from)?;
            }
        }
        s.check(&self.nodes)?;
        for (k, v) in &self.outputs {
            if let Some(w) = v.iter().find(|w| s.find(&w.src).is_none()) {
                return Err(Diagnostic::error("E320", format!("output `{k}` refers to missing operator {}", w.src)));
            }
        }
        if self.nodes.iter().all(|n| container(&n.id).is_none()) {
            self.nodes.iter().try_for_each(|n| self.check_above(n))?;
        }
        self.check_time(t)
    }

    /// Class, name and parameters of one operator. `unique` says that no other one before it has the name.
    fn check_node(&self, t: &Target, n: &Node, unique: bool) -> Res<()> {
        let Some(c) = t.catalog.classes.get(&n.class) else {
            return fail("E301", n, format!("operator class {} is not in the catalog", n.class));
        };
        if c.family != n.family {
            return fail("E320", n, format!("{} belongs to {}, not {}", n.class, c.family, n.family));
        }
        if is_root(&n.id) != (n.name == ROOT_NAME) || !is_root(&n.id) && !valid_path(&n.name) || !unique {
            return fail("E202", n, format!("operator name {:?} is invalid or used twice", n.name));
        }
        let controls = n.own_params();
        for (p, d) in &n.params {
            let own = p.starts_with(FLAG)
                || p == NAMED
                || (p == CONTROLS || p == INITIAL) && n.id.ends_with("/@")
                || p == CONTROLS && n.params.contains_key(CLONE)
                || is_custom(p) && (tdc_schema::controls::find(&controls, p).is_some() || t.custom(&n.class).contains_key(p))
                || p == TOX && t.tox(&n.class).is_some()
                || p == UNDER
                    && n.family == "COMP"
                    && matches!(d, Driver::Reference { .. } | Driver::References { .. } | Driver::ResetToDefault | Driver::KeepObserved);
            if !own && !c.params.contains_key(p) {
                return fail("E302", n, format!("{} has no parameter `{p}`", n.class));
            }
            let named: Vec<&str> = if let Driver::Expression { .. } = d { vec![] } else { d.sources() };
            if let Some(x) = named.into_iter().find(|x| !x.starts_with(EXTERNAL) && self.node(x).is_none()) {
                return fail("E320", n, format!("parameter `{p}` refers to missing operator {x}"));
            }
        }
        Ok(())
    }

    /// Checks that components exist, contain what their ids say, and that no wire crosses their border.
    pub fn check_components(&self) -> Res<()> {
        for n in &self.nodes {
            let fail = |code: &str, m: String| Err(Diagnostic::error(code, m).path(&n.id));
            let home = container(&n.id);
            let folder = home.map_or(Some(""), |c| self.node(c).map(|c| c.name.as_str()));
            let Some(folder) = folder else { return fail("E202", format!("the component of {} does not exist", n.name)) };
            if folder_of(&n.name) != folder {
                return fail(
                    "E202",
                    format!("{} belongs into {folder:?}; a component that was renamed by hand needs its old name back", n.name),
                );
            }
            // One outside the program is known by its name alone, which says in which network it stands.
            let near = |src: &str| match src.strip_prefix(EXTERNAL) {
                Some(name) => home.is_none() || folder_of(name) == folder,
                None => container(src) == home,
            };
            if let Some(w) = n.inputs.iter().flatten().find(|w| !near(&w.src)) {
                return fail("E320", format!("the wire {} -> {} crosses the border of a component", w.src, n.id));
            }
            self.check_above(n)?;
        }
        Ok(())
    }

    /// A wire from top to bottom joins two components of one network. Nothing can lead it through a border.
    fn check_above(&self, n: &Node) -> Res<()> {
        let above = n.params.get(UNDER).map(Driver::sources).unwrap_or_default();
        let near = |id: &&str| match id.strip_prefix(EXTERNAL) {
            Some(name) => container(&n.id).is_none() && !name.contains('/'),
            None => container(id) == container(&n.id),
        };
        let Some(far) = above.into_iter().find(|id| !near(id)) else { return Ok(()) };
        let m = format!("{} cannot stand under {far}, which is in another network; no wire from top to bottom leaves a component", n.name);
        let fix = "a component in another one already moves with it; for a 3D object elsewhere use `:parentxformsrc \"specify\" :parentobject (ref ...)`";
        Err(Diagnostic::error("E320", m).path(&n.id).fix(fix, None))
    }

    /// Rejects instantaneous cycles through wires and parameter drivers of concrete operators.
    fn check_time(&self, t: &Target) -> Res<()> {
        let Some(path) = self.circle(t, &|_| true) else { return Ok(()) };
        Err(Diagnostic::error("E410", format!("operators form an instantaneous cycle: {}", way(&path))))
    }

    /// The shortest instantaneous cycle that leads through one of the operators with such an id: ids, and the parameter where it is only that.
    pub fn circle(&self, t: &Target, which: &dyn Fn(&str) -> bool) -> Option<Vec<(&str, Option<&str>)>> {
        let index: BTreeMap<&str, usize> = self.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let borders = self.borders(t);
        let mut all: Vec<Uses> = self.nodes.iter().map(|n| Uses { class: &n.class, ..Uses::default() }).collect();
        let at = |id: &str| index.get(id).copied();
        for (to, n) in self.nodes.iter().enumerate() {
            let late = t.delays_wires(&n.class);
            for (slot, w) in n.inputs.iter().enumerate().filter_map(|(i, w)| Some((i as u32, w.as_ref()?))) {
                let from = borders.get(&(w.src.as_str(), LEAVE, w.out)).copied().or(at(&w.src));
                // A wire to a component goes to the operator at its border.
                let to = borders.get(&(n.id.as_str(), ENTER, slot)).copied().unwrap_or(to);
                all[to].data.extend(from.map(|from| Need::Data { from, late }));
            }
            let params = n.params.iter().map(|(p, d)| (p.as_str(), needs(d, t.delays(&n.class, p), &at)));
            all[to].params = params.filter(|p| !p.1.is_empty()).collect();
        }
        let path: Vec<Place> = Flow::of(&all, t).cycle_through(&|i| which(&self.nodes[i].id))?;
        // A parameter keeps the name that it has in the node.
        let own = |i: usize, p: &str| self.nodes[i].params.get_key_value(p).map(|x| x.0.as_str());
        Some(path.into_iter().map(|(i, p)| (self.nodes[i].id.as_str(), p.and_then(|p| own(i, p)))).collect())
    }
}

/// A cycle as messages show it.
pub fn way(path: &[(&str, Option<&str>)]) -> String {
    let name = |(id, p): &(&str, Option<&str>)| p.map_or(id.to_string(), |p| format!("{id}.{p}"));
    path.iter().map(name).collect::<Vec<_>>().join(" -> ")
}
