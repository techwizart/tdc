//! Dependencies between the operators of a native graph, and what the contracts say about each operator.
use crate::contract::{
    Contract, Contracts, Delayed, Demand, Domain, Effects, Fact, Flag, Found, InputRule, Inputs, Level, Output, Slice, State, Time,
    Transfer,
};
use crate::scenario::{Arrival, Flags};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tdc_ir::graph::{Driver, EXTERNAL, Graph, Node};
use tdc_ir::graph::{FLAG, container};
use tdc_ir::kernel::cook::{Link, Tri, both};

/// How the contracts are read.
#[derive(Clone, Debug)]
pub struct Reading<'a> {
    pub contracts: &'a Contracts,
    /// Facts below this level count as unknown.
    pub trust: Level,
    pub assume: &'a BTreeMap<String, Value>,
    pub flags: &'a BTreeMap<String, Flags>,
    pub inputs: &'a BTreeMap<String, Arrival>,
    pub cooking: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Wire,
    Reference,
    Expression,
    Export,
    Bind,
    /// A text parameter that holds the name of an operator. Whether it means that operator is open.
    Text,
}

/// `to` reads a result of `from`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dependency {
    #[serde(skip)]
    pub from: usize,
    #[serde(skip)]
    pub to: usize,
    pub kind: Kind,
    /// Input slot or parameter.
    pub place: String,
    /// A request for `to` reaches `from`.
    #[serde(serialize_with = "word")]
    pub asks: Tri,
    /// A cook of `from` is a reason for `to`.
    #[serde(serialize_with = "word")]
    pub tells: Tri,
    /// Reads the result of the previous frame.
    pub delayed: bool,
    /// Part of a cycle within one frame. It is followed with a delay and never with certainty.
    pub cyclic: bool,
}

pub fn text(t: Tri) -> &'static str {
    match t {
        Tri::No => "no",
        Tri::Maybe => "maybe",
        Tri::Yes => "yes",
    }
}

pub fn word<S: serde::Serializer>(t: &Tri, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(text(*t))
}

#[derive(Clone, Debug)]
pub struct Operator {
    pub id: String,
    pub class: String,
    pub family: String,
    /// Outside of the network. Nothing is known about it.
    pub external: bool,
    /// Reason of its own in a frame in which the timeline moves, and in one in which it stands still.
    pub moving: Tri,
    pub standing: Tri,
    /// Asks for itself every frame.
    pub demand: Tri,
    pub runs: Tri,
    pub through: bool,
    /// A cook is a reason for readers.
    pub emits: Tri,
    /// Readers get a reason only if the result changed.
    pub selective: bool,
    /// Nothing if unknown.
    pub state: Option<State>,
    pub effects: Option<Effects>,
    pub domain: Option<Domain>,
    pub transfer: Option<Transfer>,
    pub sliced: Tri,
    /// Weakest evidence among the facts that decide when it cooks.
    pub level: Level,
    /// Facts that the contracts leave open here.
    pub unknown: Vec<String>,
    pub flags: Flags,
    /// Samples per second, if the graph sets it.
    pub rate: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Network {
    pub ops: Vec<Operator>,
    pub index: HashMap<String, usize>,
    pub deps: Vec<Dependency>,
    /// Position of every operator in an order that follows the links.
    pub position: Vec<usize>,
    pub order: Vec<usize>,
    /// Dependencies within a frame, by position and sorted for the kernel, and the dependency behind each.
    pub links: Vec<Link>,
    pub behind: Vec<usize>,
    /// Delayed and cyclic dependencies.
    pub late: Vec<usize>,
    /// Groups of operators that depend on each other within one frame.
    pub cycles: Vec<Vec<usize>>,
}

/// One answer for several possible values.
fn agree(v: impl IntoIterator<Item = Tri>) -> Tri {
    let mut v = v.into_iter();
    let first = v.next().unwrap_or(Tri::Maybe);
    if v.all(|x| x == first) { first } else { Tri::Maybe }
}

struct Reader<'a> {
    r: &'a Reading<'a>,
    c: Contract,
    cap: Level,
    class: &'a str,
    node: &'a Node,
    level: Level,
    unknown: Vec<String>,
}

impl Reader<'_> {
    /// Value of a parameter, or nothing if something drives it or no source says what it is.
    fn param(&self, p: &str) -> (Option<Value>, Level) {
        match self.node.params.get(p) {
            Some(Driver::Constant { value }) => (Some(value.clone()), Level::ExperimentallyVerified),
            Some(Driver::ResetToDefault) | None => {
                if let Some(v) = self.r.assume.get(&format!("{}.{p}", self.class)) {
                    return (Some(v.clone()), Level::Inferred);
                }
                match self.c.defaults.get(p) {
                    Some(d) if d.level.min(self.cap) >= self.r.trust => (Some(d.value.clone()), d.level),
                    _ => (None, Level::ExperimentallyVerified),
                }
            }
            Some(_) => (None, Level::ExperimentallyVerified),
        }
    }

    fn find<T: Clone + PartialEq>(&self, f: &Option<Fact<T>>) -> Found<T> {
        let open = Found { options: vec![], level: Level::Unknown };
        let Some(f) = f else { return open };
        let mut v = f.find(&|p| self.param(p));
        v.level = v.level.min(self.cap);
        if v.level < self.r.trust { open } else { v }
    }

    /// Reads a fact that decides about scheduling and remembers how well it is known.
    fn decide<T: Clone + PartialEq>(&mut self, name: &str, f: &Option<Fact<T>>, tri: impl Fn(&T) -> Tri) -> Tri {
        let v = self.find(f);
        let t = agree(v.options.iter().map(tri));
        self.level = self.level.min(v.level);
        if t == Tri::Maybe {
            self.unknown.push(name.into());
        }
        t
    }

    fn describe<T: Copy + PartialEq>(&self, f: &Option<Fact<T>>, unknown: T) -> Option<T> {
        match self.find(f).options[..] {
            [v] if v != unknown => Some(v),
            _ => None,
        }
    }

    /// Which of `n` inputs are asked.
    fn slots(&mut self, n: usize) -> Vec<Tri> {
        let v = self.find(&self.c.inputs.clone());
        let mut answers: Vec<Vec<Tri>> = vec![];
        for o in &v.options {
            answers.push(match o {
                Inputs::Rule(InputRule::All) => vec![Tri::Yes; n],
                Inputs::Rule(InputRule::IndexedByFirst) => (0..n).map(|i| if i == 0 || n == 2 { Tri::Yes } else { Tri::Maybe }).collect(),
                Inputs::Rule(InputRule::Weighted | InputRule::Unknown) => vec![Tri::Maybe; n],
                Inputs::Index { index, blend } => match self.param(index).0.as_ref().and_then(Value::as_f64) {
                    _ if n == 1 => vec![Tri::Yes],
                    Some(x) if x >= 0.0 && x < n as f64 => {
                        let at = x.floor() as usize;
                        let second = *blend && x.fract() > 0.0;
                        (0..n).map(|i| if i == at || second && i == at + 1 { Tri::Yes } else { Tri::No }).collect()
                    }
                    // Beyond the last input the operator may clamp or start over.
                    _ => vec![Tri::Maybe; n],
                },
            });
        }
        let r: Vec<Tri> = (0..n).map(|i| agree(answers.iter().map(|a| a[i]))).collect();
        if n > 0 {
            self.level = self.level.min(v.level);
        }
        if r.contains(&Tri::Maybe) {
            self.unknown.push("inputs".into());
        }
        r
    }
}

fn flag(f: &Flag) -> Tri {
    match f {
        Flag::Yes => Tri::Yes,
        Flag::No => Tri::No,
        Flag::Unknown => Tri::Maybe,
    }
}

impl Network {
    pub fn build(g: &Graph, r: &Reading) -> Network {
        let mut n = Network::default();
        for x in &g.nodes {
            n.index.insert(x.id.clone(), n.ops.len());
            n.ops.push(n.blank(&x.id, &x.class, &x.family));
        }
        let names: HashMap<&str, &str> = g.nodes.iter().map(|x| (x.name.as_str(), x.id.as_str())).collect();
        let cap = r.contracts.cap(&g.build);
        // A rule of the scheduler that is not trusted makes a dependency possible, not certain.
        let rule = |k: &str| match r.contracts.rules.get(k) {
            Some(f) if f.level.min(cap) >= r.trust => Tri::Yes,
            _ => Tri::Maybe,
        };
        for (i, x) in g.nodes.iter().enumerate() {
            let c = r.contracts.of(&x.class, &x.family);
            let mut e = Reader { r, c: c.clone(), cap, class: &x.class, node: x, level: Level::ExperimentallyVerified, unknown: vec![] };
            // A scenario may switch what the program says about an operator. A component passes bypass on to everything in it.
            let on = |n: &Node, flag: &str, v: bool| matches!(n.params.get(flag), Some(Driver::Constant { value }) if *value == v);
            let around = || std::iter::successors(container(&x.id), |c| container(c)).filter_map(|c| g.node(c));
            let own = |n: &Node| {
                let set = |name: &str| on(n, &format!("{FLAG}{name}"), true);
                r.flags.get(&n.id).copied().unwrap_or_else(|| Flags { lock: set("lock"), bypass: set("bypass") })
            };
            let mut flags = own(x);
            flags.bypass |= around().any(|c| own(c).bypass);
            let frozen = around().any(|c| on(c, &format!("{FLAG}allowCooking"), false));
            let mut o = n.ops[i].clone();
            o.moving = e.decide("time", &c.time, |t| match t {
                Time::Never => Tri::No,
                Time::Timeline | Time::Always => Tri::Yes,
                Time::Unknown => Tri::Maybe,
            });
            o.standing = agree(e.find(&c.time).options.iter().map(|t| match t {
                Time::Never | Time::Timeline => Tri::No,
                Time::Always => Tri::Yes,
                Time::Unknown => Tri::Maybe,
            }));
            if let Some(a) = r.inputs.get(&x.id) {
                let t = if *a == Arrival::Live { Tri::Yes } else { Tri::No };
                (o.moving, o.standing) = (t, t);
                e.unknown.retain(|u| u != "time");
                e.level = Level::Inferred;
            }
            o.runs = e.decide("runs", &c.runs, flag);
            let (keep, noted) = (e.level, e.unknown.len());
            o.demand = e.decide("demand", &c.demand, |d| match d {
                Demand::None => Tri::No,
                Demand::EveryFrame => Tri::Yes,
                Demand::Unknown => Tri::Maybe,
            });
            let through = e.decide("through", &c.through, flag);
            if e.find(&c.through).options.is_empty() {
                e.unknown.retain(|u| u != "through");
            }
            // The silence of the help about these two is the normal case. It is an assumption of the whole model.
            e.level = if e.unknown.len() > noted { e.level } else { keep };
            let out = e.find(&c.output);
            o.selective = out.options.contains(&Output::Change);
            o.emits = e.decide("output", &c.output, |v| match v {
                Output::Cook => Tri::Yes,
                Output::Change | Output::Unknown => Tri::Maybe,
            });
            if o.selective && out.options.len() == 1 {
                e.unknown.retain(|u| u != "output");
            }
            let late = e.find(&c.delayed);
            let late: Vec<Delayed> = if late.options.is_empty() { vec![Delayed::default()] } else { late.options };
            o.state = e.describe(&c.state, State::Unknown);
            o.effects = e.describe(&c.effects, Effects::Unknown);
            o.domain = e.describe(&c.domain, Domain::Unknown);
            o.transfer = e.describe(&c.transfer, Transfer::Unknown);
            o.sliced = agree(e.find(&c.slice).options.iter().map(|s| match s {
                Slice::Whole => Tri::No,
                Slice::Sliced => Tri::Yes,
                Slice::Unknown => Tri::Maybe,
            }));
            o.rate = match x.params.get("rate") {
                Some(Driver::Constant { value }) => value.as_f64().filter(|v| v.is_finite() && *v > 0.0),
                _ => None,
            };
            let still = flags.lock || frozen || !r.cooking;
            o.through = !still && (flags.bypass || through == Tri::Yes);
            if through == Tri::Maybe && c.through.is_some() && !o.through && e.unknown.iter().any(|u| u == "through") {
                o.runs = both(o.runs, Tri::Maybe);
            }

            let slots = e.slots(x.inputs.len());
            let wired = agree(late.iter().map(|d| if d.wires { Tri::Yes } else { Tri::No }));
            for (s, w) in x.inputs.iter().enumerate() {
                let Some(w) = w else { continue };
                let (asks, tells) = match (o.through, s) {
                    (true, 0) => (Tri::Yes, Tri::Yes),
                    (true, _) => (Tri::No, Tri::No),
                    // A result that nobody asked for may still count as a new input.
                    _ => (both(slots[s], rule("request.wire")), if slots[s] == Tri::Yes { rule("reason.wire") } else { Tri::Maybe }),
                };
                let delayed = !o.through && wired != Tri::No;
                let asks = if delayed { if wired == Tri::Yes { Tri::No } else { Tri::Maybe } } else { asks };
                let tells = if wired == Tri::Maybe && delayed { both(tells, Tri::Maybe) } else { tells };
                n.depend(g, &w.src, i, Kind::Wire, format!("in.{s}"), asks, tells, delayed);
                if delayed && wired == Tri::Maybe {
                    n.depend(g, &w.src, i, Kind::Wire, format!("in.{s}"), asks, tells, false);
                }
            }
            for (p, d) in x.params.iter().filter(|p| !p.0.starts_with('@')) {
                let (kind, sources): (Kind, Vec<&str>) = match d {
                    Driver::Reference { .. } | Driver::References { .. } => (Kind::Reference, d.sources()),
                    Driver::Expression { reads, .. } => (Kind::Expression, reads.iter().map(String::as_str).collect()),
                    Driver::Bind { target, .. } => (Kind::Bind, vec![target]),
                    Driver::Export { source, .. } => (Kind::Export, vec![source]),
                    Driver::KeepObserved => {
                        e.unknown.push(format!("par.{p}: set by hand"));
                        continue;
                    }
                    Driver::Constant { value: Value::String(s) } => {
                        let last = s.split_whitespace().filter_map(|w| w.rsplit('/').next());
                        (Kind::Text, last.filter_map(|w| names.get(w).copied()).filter(|id| *id != x.id).collect())
                    }
                    Driver::Constant { .. } | Driver::ResetToDefault => continue,
                };
                if let Driver::Expression { source, .. } = d
                    && source != "channel"
                    && source != "td-expr"
                {
                    e.unknown.push(format!("par.{p}: free expression"));
                }
                let name = format!("{kind:?}").to_lowercase();
                let mut asks = rule(&format!("request.{name}"));
                let tells = rule(&format!("reason.{name}"));
                let delayed = kind == Kind::Reference && late.iter().any(|d| d.params.contains(p));
                if delayed {
                    asks = Tri::Maybe;
                }
                if let Some(f) = c.references.get(p) {
                    asks = both(asks, agree(e.find(&Some(f.clone())).options.iter().map(flag)));
                }
                let (asks, tells) = if o.through { (Tri::No, Tri::No) } else { (asks, tells) };
                let mut seen = BTreeSet::new();
                for s in sources {
                    if seen.insert(s) {
                        n.depend(g, s, i, kind, format!("par.{p}"), asks, tells, delayed);
                    }
                }
            }
            if e.unknown.iter().any(|u| u.starts_with("par.")) {
                o.moving = o.moving.max(Tri::Maybe);
                o.standing = o.standing.max(Tri::Maybe);
                e.level = Level::Unknown;
            }
            if still {
                o.runs = Tri::No;
            }
            o.level = e.level;
            o.unknown = e.unknown;
            o.flags = flags;
            n.ops[i] = o;
            if still {
                // A request ends at an operator that may not cook.
                n.deps.iter_mut().filter(|d| d.to == i).for_each(|d| d.asks = Tri::No);
            }
        }
        n.arrange();
        n
    }

    fn blank(&self, id: &str, class: &str, family: &str) -> Operator {
        Operator {
            id: id.into(),
            class: class.into(),
            family: family.into(),
            external: false,
            moving: Tri::Maybe,
            standing: Tri::Maybe,
            demand: Tri::Maybe,
            runs: Tri::Yes,
            through: false,
            emits: Tri::Maybe,
            selective: false,
            state: None,
            effects: None,
            domain: None,
            transfer: None,
            sliced: Tri::Maybe,
            level: Level::Unknown,
            unknown: vec![],
            flags: Flags::default(),
            rate: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn depend(&mut self, g: &Graph, from: &str, to: usize, kind: Kind, place: String, asks: Tri, tells: Tri, delayed: bool) {
        let from = match self.index.get(from) {
            Some(i) => *i,
            None => {
                let family = g.externals.get(from.strip_prefix(EXTERNAL).unwrap_or(from)).cloned().unwrap_or_default();
                let mut o = self.blank(from, "", &family);
                o.external = true;
                o.unknown.push("outside of the network".into());
                self.index.insert(from.into(), self.ops.len());
                self.ops.push(o);
                self.ops.len() - 1
            }
        };
        self.deps.push(Dependency { from, to, kind, place, asks, tells, delayed, cyclic: false });
    }

    /// Finds cycles, takes them apart and orders the rest.
    fn arrange(&mut self) {
        let n = self.ops.len();
        let mut next: Vec<Vec<usize>> = vec![vec![]; n];
        for d in self.deps.iter().filter(|d| !d.delayed) {
            next[d.from].push(d.to);
        }
        let group = components(&next);
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, c) in group.iter().enumerate() {
            members.entry(*c).or_default().push(i);
        }
        for d in self.deps.iter_mut().filter(|d| !d.delayed && group[d.from] == group[d.to]) {
            d.cyclic = true;
            d.asks = both(d.asks, Tri::Maybe);
            d.tells = both(d.tells, Tri::Maybe);
        }
        let own: BTreeSet<usize> = self.deps.iter().filter(|d| d.cyclic).map(|d| d.to).collect();
        self.cycles = members.into_values().filter(|m| m.iter().any(|i| own.contains(i))).collect();
        self.cycles.sort();
        for i in self.cycles.iter().flatten() {
            let o = &mut self.ops[*i];
            o.moving = o.moving.max(Tri::Maybe);
            o.standing = o.standing.max(Tri::Maybe);
            o.level = Level::Unknown;
            o.unknown.push("cycle within a frame".into());
        }
        let mut missing = vec![0usize; n];
        let mut after: Vec<Vec<usize>> = vec![vec![]; n];
        for d in self.deps.iter().filter(|d| !d.delayed && !d.cyclic) {
            missing[d.to] += 1;
            after[d.from].push(d.to);
        }
        let mut ready: BTreeSet<usize> = (0..n).filter(|i| missing[*i] == 0).collect();
        while let Some(i) = ready.pop_first() {
            self.order.push(i);
            for &t in &after[i] {
                missing[t] -= 1;
                if missing[t] == 0 {
                    ready.insert(t);
                }
            }
        }
        self.position = vec![0; n];
        for (p, i) in self.order.iter().enumerate() {
            self.position[*i] = p;
        }
        let (mut now, mut late) = (vec![], vec![]);
        for (k, d) in self.deps.iter().enumerate() {
            if d.delayed || d.cyclic { late.push(k) } else { now.push(k) }
        }
        now.sort_by_key(|k| (self.position[self.deps[*k].to], self.position[self.deps[*k].from], *k));
        self.links = now
            .iter()
            .map(|k| {
                let d = &self.deps[*k];
                Link { from: self.position[d.from], to: self.position[d.to], asks: d.asks, tells: d.tells }
            })
            .collect();
        (self.behind, self.late) = (now, late);
    }
}

/// Strongly connected components without recursion. Equal numbers: same component.
fn components(next: &[Vec<usize>]) -> Vec<usize> {
    const NEW: usize = usize::MAX;
    let n = next.len();
    let (mut seen, mut low, mut group) = (vec![NEW; n], vec![0; n], vec![NEW; n]);
    let (mut stack, mut count) = (vec![], 0);
    for start in 0..n {
        if seen[start] != NEW {
            continue;
        }
        let mut work = vec![(start, 0)];
        while let Some((v, at)) = work.pop() {
            if at == 0 {
                (seen[v], low[v]) = (count, count);
                count += 1;
                stack.push(v);
            }
            if let Some(&w) = next[v].get(at) {
                work.push((v, at + 1));
                if seen[w] == NEW {
                    work.push((w, 0));
                } else if group[w] == NEW {
                    low[v] = low[v].min(seen[w]);
                }
                continue;
            }
            if low[v] == seen[v] {
                while let Some(w) = stack.pop() {
                    group[w] = v;
                    if w == v {
                        break;
                    }
                }
            }
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[v]);
            }
        }
    }
    group
}
