//! Tries the program before it is given out: what the compiler makes of it must be the observed network. What differs is learned for the next attempt.
use super::{Importer, Op, Par};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::Object;
use tdc_ir::graph::{Driver, EXTERNAL, Graph, Node, Wire, folder_of};
use tdc_schema::schema::Target;
use tdc_syntax::diag::Diagnostic;

/// Where the network of a program differs from the observed one.
#[derive(Default)]
struct Differences {
    /// Operator and parameter of the references that come out different.
    refs: Vec<(String, String)>,
    /// The first other difference in each component. The empty name is the top level.
    wrong: BTreeMap<String, String>,
}

impl Differences {
    fn say(&mut self, home: &str, why: String) {
        self.wrong.entry(home.into()).or_insert(why);
    }
}

/// Why the compiler does not take the source. A network can hold values that a program must not have, such as a negative number of copies.
pub(super) fn refusal(source: &str, patch: &str, t: &Target, root: &str) -> Option<Box<Diagnostic>> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = tdc_backend::lower::Policy { level: tdc_backend::lower::Level::Native, rules: vec![], assets: &assets };
    let budget = tdc_syntax::expand::Budget::default();
    let job = tdc_compiler::compiler::Job { file: "imported.tdl", text: source, sources: &libs, patch, target: t, budget, strict: false };
    job.native(&policy, root).err()
}

impl<'a> Importer<'a> {
    /// Lets the compiler make the borders of the components for this program and compares them with the network. False if they differ; what
    /// was learned then changes the next attempt.
    pub(super) fn rehearse(&mut self) -> bool {
        if self.open.is_empty() {
            return true;
        }
        let mut g = self.program();
        if let Err(e) = tdc_backend::lower::components(&mut g, &mut Default::default(), self.target) {
            self.close_refused(&e);
            return false;
        }
        let first = g.clone();
        g.keep_connectors(&|n| {
            let o = self.snapshot.object(&n.name)?;
            o.params.get(n.params.keys().next()?).map_or(Some(0.0), |v| v["value"].as_f64())
        });
        let found = self.compare(&g, &first);
        self.learn_differences(found)
    }

    /// The program as a graph, with nothing but what decides about borders: operators, wires and references.
    fn program(&self) -> Graph {
        let mut order = vec![];
        self.walk("", &mut order);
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
        let params = o.refs().map(|(k, ids)| (k.clone(), Driver::References { targets: ids.iter().map(|id| place(id)).collect() }));
        Node {
            id: self.program_id(&o.object.name),
            name: o.object.name.clone(),
            class: o.object.class.clone(),
            family: o.class.family.clone(),
            state_id: None,
            position: [0, 0],
            inputs,
            params: params.collect(),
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
        self.learned.closed.extend(names.into_iter().map(|n| (n.to_string(), e.message.clone())));
    }

    /// `first` is `g` before its connectors were put into the order of the network.
    fn compare(&self, g: &Graph, first: &Graph) -> Differences {
        let mut found = Differences::default();
        for (n, before) in g.nodes.iter().zip(&first.nodes) {
            let home = if self.open.contains(n.name.as_str()) { n.name.as_str() } else { folder_of(&n.name) };
            let Some(o) = self.snapshot.object(&n.name).filter(|o| o.class == n.class) else {
                found.say(home, format!("the program would give it the operator {}, which is not there", n.name));
                continue;
            };
            if !self.same_wires(g, n, o) {
                found.say(home, format!("the wires of {} go another way than a program leads them", n.name));
            }
            for (k, d) in &n.params {
                if let Driver::Constant { value } = d {
                    let have = o.params.get(k).map_or(Some(0.0), |v| v["value"].as_f64());
                    if value.as_f64() != have || before.params[k] != *d && self.is_enter(&n.name) {
                        found.say(home, format!("the connector of {} has another place than in a program", n.name));
                    }
                } else if !self.same_reference(g, n, k, d) {
                    found.refs.push((n.name.clone(), k.clone()));
                }
            }
        }
        for b in self.borders.values().filter(|b| g.nodes.iter().all(|n| n.name != **b)) {
            found.say(folder_of(b), format!("nothing in the source needs {b}"));
        }
        found
    }

    fn same_wires(&self, g: &Graph, n: &Node, o: &Object) -> bool {
        let mut have: Vec<Option<(&str, u64)>> = o.inputs.iter().map(|w| self.origin(w)).collect();
        while have.last().is_some_and(Option::is_none) {
            have.pop();
        }
        let want: Vec<Option<(String, u64)>> = n.inputs.iter().map(|w| w.as_ref().map(|w| (g.name_of(&w.src), u64::from(w.out)))).collect();
        want.iter().map(|w| w.as_ref().map(|w| (w.0.as_str(), w.1))).eq(have)
    }

    fn same_reference(&self, g: &Graph, n: &Node, param: &str, d: &Driver) -> bool {
        let want: Vec<String> = d.sources().iter().map(|t| g.name_of(t)).collect();
        let i = self.index[n.name.as_str()];
        matches!(&self.ops[i].params[param], Par::Ref { seen, .. } if *seen == want)
    }

    /// Takes one kind of difference at a time into the next attempt. True if there is none.
    fn learn_differences(&mut self, Differences { refs, wrong }: Differences) -> bool {
        // A reference that comes out differently can make the borders differ, so it goes first.
        if !refs.is_empty() {
            let why = "a program leads this reference through the border of the component";
            self.learned.kept.extend(refs.into_iter().map(|k| (k, why)));
            return false;
        }
        let list = |n: &String| self.snapshot.object(n).is_some_and(|o| !o.inputs.is_empty()) && !self.learned.listed.contains(n);
        let more: Vec<String> = wrong.keys().filter(|n| list(n)).cloned().collect();
        if !more.is_empty() {
            self.learned.listed.extend(more);
            return false;
        }
        let ok = wrong.is_empty();
        for (n, why) in wrong {
            // At the top level only a component can be the reason.
            let all: Vec<String> =
                if n.is_empty() { self.open.iter().filter(|o| !o.contains('/')).map(|o| o.to_string()).collect() } else { vec![n] };
            self.learned.closed.extend(all.into_iter().map(|n| (n, why.clone())));
        }
        ok
    }

    /// Keeps the settings of an operator that the compiler refuses. False if nothing can be kept.
    pub(super) fn learn(&mut self, d: &Diagnostic) -> bool {
        // Only a value that the contracts refuse. Any other reason is no fault of a setting.
        let Some(at) = d.logical_path.as_ref().filter(|_| d.code == "E313") else { return false };
        let Some(o) = self.ops.iter().find(|o| self.program_id(&o.object.name) == *at) else { return false };
        let limited = |k: &str| {
            self.target
                .settings(&o.object.class, k)
                .any(|s| s.min.is_some() || s.max.is_some() || s.not_above.is_some() || !s.names_from.is_empty())
        };
        let open: Vec<&String> = o.params.iter().filter(|(k, p)| !matches!(p, Par::Keep) && limited(k)).map(|p| p.0).collect();
        let said = |k: &&&String| d.message.contains(&format!(".{k} ")) || d.message.contains(&format!("`{k}`"));
        let named: Vec<&String> = open.iter().filter(said).copied().collect();
        let all: Vec<(String, String)> =
            if named.is_empty() { open } else { named }.into_iter().map(|k| (o.object.name.clone(), k.clone())).collect();
        let found = !all.is_empty();
        self.learned.kept.extend(all.into_iter().map(|k| (k, "a program must not have this value")));
        found
    }
}
