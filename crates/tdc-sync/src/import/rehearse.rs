//! Tries the program before it is given out: what the compiler makes of it must be the observed network. What differs is learned for the next attempt.
use super::{Importer, Op, PASSES, Par};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::Object;
use tdc_ir::contracts::uses;
use tdc_ir::graph::{CONTROLS, Driver, ENTER, EXTERNAL, Graph, LEAVE, NAMED, Node, Wire, border, connector, folder_of, is_custom};
use tdc_syntax::diag::Diagnostic;

/// Where the network of a program differs from the observed one.
#[derive(Default)]
struct Differences {
    /// Operator and parameter of the references that come out different.
    refs: Vec<(String, String)>,
    /// The first other difference in each component. The empty name is the top level.
    wrong: BTreeMap<String, String>,
}

/// What `Graph::name_of` says, with the names of all operators at hand.
fn called<'x>(names: &BTreeMap<&str, &'x str>, id: &'x str) -> &'x str {
    id.strip_prefix(EXTERNAL).unwrap_or_else(|| names.get(id).copied().unwrap_or(id))
}

impl Differences {
    fn say(&mut self, home: &str, why: String) {
        self.wrong.entry(home.into()).or_insert(why);
    }
}

impl<'a> Importer<'a> {
    /// Lets the compiler make the borders of the components for this program and compares them with the network. False if they differ; what
    /// was learned then changes the next attempt.
    pub(super) fn rehearse(&mut self) -> bool {
        if self.open.is_empty() {
            return true;
        }
        let mut g = self.program();
        if let Err(e) = tdc_backend::lower::components(&mut g, &mut Default::default(), self.target, &Default::default()) {
            self.close_refused(&e);
            return false;
        }
        g.settle_names().expect("names of the network");
        self.call_borders(&mut g);
        let first = g.clone();
        g.keep_connectors(self.target, &|n| {
            let o = self.object(&n.name)?;
            o.params.get(n.params.keys().next()?).map_or(Some(0.0), |v| v["value"].as_f64())
        });
        let found = self.compare(&g, &first);
        self.learn_differences(found)
    }

    /// Operators at a border keep the names that people gave them, where the plan will keep them as well: in what is taken over, and where the program
    /// made the operator under its own identity.
    fn call_borders(&self, g: &mut Graph) {
        let known = g.nodes.iter().filter(|n| border(&n.id).is_none()).map(|n| (n.id.clone(), n.name.clone())).collect();
        let s = self.snapshot;
        let kept = |id: &str, name: &str| s.covers(name) || self.object(name).and_then(|o| s.by_logical(o)) == Some(id);
        let new: BTreeMap<String, String> =
            crate::sync::borders(g, s, &known, self.target).into_iter().filter(|(id, n)| kept(id, n)).collect();
        for n in &mut g.nodes {
            if let Some(name) = new.get(&n.id) {
                n.name = name.clone();
            }
        }
    }

    /// The program as a graph, with nothing but what decides about borders: operators, wires and references.
    fn program(&self) -> Graph {
        let mut order = vec![];
        self.walk("", &self.groups(&self.edges()), &mut order);
        let nodes: Vec<Node> = order.iter().map(|i| self.node(&self.ops[*i])).collect();
        let wires = nodes.iter().flat_map(|n| n.inputs.iter().flatten()).map(|w| w.src.as_str());
        let refs = nodes.iter().flat_map(|n| n.params.values()).flat_map(Driver::sources);
        let outside = wires.chain(refs).filter_map(|id| id.strip_prefix(EXTERNAL));
        let externals = outside.map(|n| (n.to_string(), self.family(n))).collect();
        Graph {
            format: String::new(),
            target: String::new(),
            build: String::new(),
            root: self.snapshot.root.clone(),
            module: String::new(),
            patch: self.patch.into(),
            policy: String::new(),
            nodes,
            externals,
            outputs: vec![],
            unresolved: vec![],
            blockers: vec![],
            pulses: vec![],
            generated: BTreeSet::new(),
            edges: BTreeSet::new(),
            ordered: BTreeSet::new(),
            optimized: None,
        }
    }

    fn node(&self, o: &Op) -> Node {
        let place = |id: &str| match self.place_index(id) {
            Some(i) => self.program_id(&self.ops[i].object.name),
            None => format!("{EXTERNAL}{}", self.outer_name(id)),
        };
        let mut inputs = vec![];
        if self.lists_inputs(o) {
            inputs.resize(o.wires.last().map_or(0, |w| w.slot + 1), None);
            for w in &o.wires {
                inputs[w.slot] = Some(Wire { src: place(&w.id), out: w.out as u32 });
            }
        }
        // A bind is not led through a border, everything else is.
        let params = o.refs().map(|(k, ids)| {
            let d = match &o.params[k] {
                Par::Bind { id, param, .. } => Driver::Bind { target: place(id), param: param.clone() },
                // Only what it reads of data goes through a border.
                Par::Expression { body, keys, ids, .. } => {
                    let (mut reads, mut values) = (vec![], BTreeMap::new());
                    for (key, id) in keys.iter().zip(ids) {
                        let (mut params, mut whole) = (vec![], false);
                        uses(body, key, &mut params, &mut whole);
                        if !whole {
                            values.insert(place(id), params.into_iter().map(String::from).collect());
                        }
                        reads.push(place(id));
                    }
                    Driver::Expression { expr: String::new(), reads, values, source: "td-expr".into() }
                }
                _ => Driver::References { targets: ids.iter().map(|id| place(id)).collect() },
            };
            (k.clone(), d)
        });
        // Without the list nobody would know the custom parameters among them.
        let list = o.object.params.get(CONTROLS).map(|v| (CONTROLS.to_string(), Driver::Constant { value: v["value"].clone() }));
        let list = list.filter(|_| o.refs().any(|(k, _)| is_custom(k)));
        // The place of an In or Out operator decides which connector it is.
        let place = connector(self.target, &o.object.class).filter(|_| o.object.name.contains('/')).map(|(_, order)| {
            let v = o.object.params.get(order).map_or(Value::from(0.0), |v| v["value"].clone());
            (order.to_string(), Driver::Constant { value: v })
        });
        let named = self.other_name(&o.object.name).map(|n| (NAMED.to_string(), Driver::Constant { value: Value::from(n) }));
        Node {
            id: self.program_id(&o.object.name),
            name: tdc_backend::lower::node_name(&self.program_id(&o.object.name)),
            class: o.object.class.clone(),
            family: o.class.family.clone(),
            state_id: None,
            position: [0, 0],
            inputs,
            params: params.chain(list).chain(named).chain(place).collect(),
            content: None,
            after: vec![],
            effects: vec![],
        }
    }

    /// Family of an operator outside the program.
    fn family(&self, name: &str) -> String {
        let ty = self.externals.get(name).map_or("OP", String::as_str);
        let class = ty.strip_prefix("td/").and_then(|c| self.target.catalog.classes.get(c));
        class.map_or(ty, |c| &c.family).to_string()
    }

    /// The compiler cannot make the borders. The innermost component around the place that it names is not taken apart, or all of them.
    fn close_refused(&mut self, e: &Diagnostic) {
        let at = e.logical_path.as_deref().unwrap_or_default();
        let one = self.open.iter().filter(|n| at.starts_with(&self.program_id(n))).max_by_key(|n| n.len()).copied();
        let names: Vec<&str> = one.map_or_else(|| self.open.iter().copied().collect(), |n| vec![n]);
        let all = names.into_iter().map(|n| (n.to_string(), e.message.clone())).collect();
        self.give_up(all);
    }

    /// `first` is `g` before its connectors were put into the order of the network.
    fn compare(&self, g: &Graph, first: &Graph) -> Differences {
        let mut found = Differences::default();
        let names: BTreeMap<&str, &str> = g.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect();
        for (n, before) in g.nodes.iter().zip(&first.nodes) {
            let home = if self.open.contains(n.name.as_str()) { n.name.as_str() } else { folder_of(&n.name) };
            let Some(o) = self.object(&n.name).filter(|o| o.class == n.class) else {
                found.say(home, format!("the program would give it the operator {}, which is not there", n.name));
                continue;
            };
            if !self.same_wires(&names, n, o) {
                found.say(home, format!("the wires of {} go another way than a program leads them", n.name));
            }
            for (k, d) in &n.params {
                if let Driver::Constant { value } = d {
                    let have = o.params.get(k).map_or(Some(0.0), |v| v["value"].as_f64());
                    if value.as_f64() != have || before.params[k] != *d && self.is_enter(&n.name) {
                        found.say(home, format!("the connector of {} has another place than in a program", n.name));
                    }
                } else if !self.same_reference(&names, n, k, d) {
                    found.refs.push((n.name.clone(), k.clone()));
                }
            }
        }
        let made: BTreeSet<&str> = names.into_values().collect();
        for b in self.borders.values().filter(|b| !made.contains(**b)) {
            found.say(folder_of(b), format!("nothing in the source needs {b}"));
        }
        found
    }

    fn same_wires(&self, names: &BTreeMap<&str, &str>, n: &Node, o: &Object) -> bool {
        let mut have: Vec<Option<(&str, u64)>> = o.inputs.iter().map(|w| self.origin(w)).collect();
        while have.last().is_some_and(Option::is_none) {
            have.pop();
        }
        let want: Vec<Option<(&str, u64)>> =
            n.inputs.iter().map(|w| w.as_ref().map(|w| (called(names, &w.src), u64::from(w.out)))).collect();
        want == have
    }

    fn same_reference(&self, names: &BTreeMap<&str, &str>, n: &Node, param: &str, d: &Driver) -> bool {
        let want: Vec<&str> = d.sources().iter().map(|t| called(names, t)).collect();
        let i = self.index[n.name.as_str()];
        match &self.ops[i].params[param] {
            Par::Ref { seen, .. } | Par::Expression { seen, .. } => *seen == want,
            _ => true,
        }
    }

    /// Takes one kind of difference at a time into the next attempt. True if there is none.
    fn learn_differences(&mut self, Differences { refs, wrong }: Differences) -> bool {
        // A reference that comes out differently can make the borders differ, so it goes first.
        if !refs.is_empty() {
            self.learned.kept.extend(refs.into_iter().map(|k| (k, PASSES)));
            return false;
        }
        let list = |n: &String| self.object(n).is_some_and(|o| !o.inputs.is_empty()) && !self.learned.listed.contains(n);
        let more: Vec<String> = wrong.keys().filter(|n| list(n)).cloned().collect();
        if !more.is_empty() {
            self.learned.listed.extend(more);
            return false;
        }
        let ok = wrong.is_empty();
        let mut all = BTreeMap::new();
        for (n, why) in wrong {
            // At the top level only a component can be the reason.
            match n.is_empty() {
                true => all.extend(self.open.iter().filter(|o| !o.contains('/')).map(|o| (o.to_string(), why.clone()))),
                false => drop(all.insert(n, why)),
            }
        }
        self.give_up(all);
        ok
    }

    /// The compiler makes other connectors for these components than they have. So the source names their In and Out operators itself, or, if it did that already, does not take
    /// them apart.
    fn give_up(&mut self, all: BTreeMap<String, String>) {
        for (n, why) in all {
            let has = [ENTER, LEAVE].iter().any(|side| self.connectors.contains_key(&(n.as_str(), *side)));
            if !has || !self.learned.named.insert(n.clone()) {
                self.learned.closed.insert(n, why);
            }
        }
    }

    /// Why nobody could send the source: the compiler does not take it, or its network has something that blocks every plan. A network can hold values
    /// that a program must not have, such as a negative number of copies.
    pub(super) fn refusal(&self, source: &str) -> Option<Box<Diagnostic>> {
        let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
        let policy = tdc_backend::lower::Policy { level: self.level, rules: vec![], assets: &assets };
        let (patch, target, budget) = (self.patch, self.target, self.budget.clone());
        let job = tdc_compiler::compiler::Job { file: "imported.tdl", text: source, sources: &libs, patch, target, budget, strict: false };
        job.native(&policy, &self.snapshot.root).and_then(|n| n.graph.require_applicable()).err()
    }

    /// Changes what the source says where the compiler refuses it. False if nothing there can be said in another way. Each time something is said
    /// with less of its meaning, so this comes to an end.
    pub(super) fn learn(&mut self, d: &Diagnostic) -> bool {
        // The size of a program is no fault of a parameter.
        if d.code == "E121" {
            return false;
        }
        let named = |k: &str| d.message.contains(&format!(".{k} ")) || d.message.contains(&format!("`{k}`"));
        let at = d.logical_path.as_ref().and_then(|p| self.ops.iter().position(|o| self.program_id(&o.object.name) == *p));
        let here = |i: usize| at == Some(i);
        self.learn_untyped(|i, k| here(i) && named(k))
            || d.code == "E313" && at.is_some_and(|i| self.learn_limited(i, named))
            || self.learn_untyped(|i, _| here(i))
            || self.learn_untyped(|_, _| true)
    }

    /// Keeps settings of an operator that the contracts limit: those that the message names, or else all.
    fn learn_limited(&mut self, i: usize, named: impl Fn(&str) -> bool) -> bool {
        let o = &self.ops[i];
        let limited = |k: &str| {
            self.target
                .settings(&o.object.class, k)
                .any(|s| s.min.is_some() || s.max.is_some() || s.not_above.is_some() || !s.names_from.is_empty())
        };
        let open: Vec<&String> = o.params.iter().filter(|(k, p)| !matches!(p, Par::Keep) && limited(k)).map(|p| p.0).collect();
        let said: Vec<&String> = open.iter().filter(|k| named(k)).copied().collect();
        let all: Vec<(String, String)> =
            if said.is_empty() { open } else { said }.into_iter().map(|k| (o.object.name.clone(), k.clone())).collect();
        let found = !all.is_empty();
        self.learned.kept.extend(all.into_iter().map(|k| (k, "a program must not have this value")));
        found
    }

    /// Writes those expressions, binds and controls as the network has them that `which` picks. False if none of them has a typed form any more.
    fn learn_untyped(&mut self, which: impl Fn(usize, &str) -> bool) -> bool {
        let typed = |p: &Par| matches!(p, Par::Expression { .. } | Par::Bind { .. } | Par::Control { .. });
        let all = self.ops.iter().enumerate().flat_map(|(i, o)| o.params.iter().map(move |(k, p)| (i, &o.object.name, k, p)));
        let all: Vec<(String, String)> = all.filter(|x| typed(x.3) && which(x.0, x.2)).map(|x| (x.1.clone(), x.2.clone())).collect();
        let found = !all.is_empty();
        self.learned.untyped.extend(all);
        found
    }
}
