//! Dependencies between the operators of a native graph, and what the contracts say about each operator.
mod order;
mod reader;

use crate::contract::{Contracts, Delayed, Domain, Effects, Level, State, Transfer};
use crate::scenario::{Arrival, Flags};
use reader::{Reader, agree};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tdc_ir::graph::{Driver, EXTERNAL, FLAG, Graph, Node, UNDER, container};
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

/// The operator whose dependencies are added.
struct Dependent<'a> {
    at: usize,
    node: &'a Node,
    /// It hands its first input on and does nothing itself.
    through: bool,
    /// What it reads from the previous frame, with all possible answers of the contracts.
    late: Vec<Delayed>,
}

impl Network {
    pub fn build(g: &Graph, r: &Reading) -> Network {
        let mut n = Network::default();
        for x in &g.nodes {
            n.index.insert(x.id.clone(), n.ops.len());
            n.ops.push(n.blank(&x.id, &x.class, &x.family));
        }
        let names: HashMap<&str, &str> = g.nodes.iter().map(|x| (x.name.as_str(), x.id.as_str())).collect();
        for (at, node) in g.nodes.iter().enumerate() {
            let mut e = Reader::new(g, r, node);
            let mut o = n.ops[at].clone();
            let (flags, frozen) = switches(g, r, node);
            let still = flags.lock || frozen || !r.cooking;
            e.reasons(&mut o);
            e.requests(&mut o, still, flags.bypass);
            e.output(&mut o);
            e.nature(&mut o);

            let to = Dependent { at, node, through: o.through, late: e.delayed() };
            n.wires(g, &mut e, &to);
            n.parameters(g, &mut e, &to, &names);
            if e.unknown.iter().any(|u| u.starts_with("par.")) {
                o.moving = o.moving.max(Tri::Maybe);
                o.standing = o.standing.max(Tri::Maybe);
                e.level = Level::Unknown;
            }
            if still {
                // A request ends at an operator that may not cook.
                o.runs = Tri::No;
                n.deps.iter_mut().filter(|d| d.to == at).for_each(|d| d.asks = Tri::No);
            }
            (o.level, o.unknown, o.flags) = (e.level, e.unknown, flags);
            n.ops[at] = o;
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

    /// Place of an operator that something reads. One outside of the network is added when it is first read.
    fn source(&mut self, g: &Graph, id: &str) -> usize {
        if let Some(i) = self.index.get(id) {
            return *i;
        }
        let family = g.externals.get(id.strip_prefix(EXTERNAL).unwrap_or(id)).cloned().unwrap_or_default();
        let mut o = self.blank(id, "", &family);
        o.external = true;
        o.unknown.push("outside of the network".into());
        self.index.insert(id.into(), self.ops.len());
        self.ops.push(o);
        self.ops.len() - 1
    }

    fn wires(&mut self, g: &Graph, e: &mut Reader, to: &Dependent) {
        let slots = e.slots(to.node.inputs.len());
        let waits = agree(to.late.iter().map(|d| if d.wires { Tri::Yes } else { Tri::No }));
        for (s, w) in to.node.inputs.iter().enumerate().filter_map(|(s, w)| Some((s, w.as_ref()?))) {
            let (asks, tells) = match (to.through, s) {
                (true, 0) => (Tri::Yes, Tri::Yes),
                (true, _) => (Tri::No, Tri::No),
                // A result that nobody asked for may still count as a new input.
                _ => (both(slots[s], e.rule("request.wire")), if slots[s] == Tri::Yes { e.rule("reason.wire") } else { Tri::Maybe }),
            };
            // If nobody knows whether it waits for the next frame, both are possible.
            let (asks, tells, delayed) = match waits {
                Tri::Yes if !to.through => (Tri::No, tells, &[true][..]),
                Tri::Maybe if !to.through => (Tri::Maybe, both(tells, Tri::Maybe), &[true, false][..]),
                _ => (asks, tells, &[false][..]),
            };
            let from = self.source(g, &w.src);
            for &delayed in delayed {
                let place = format!("in.{s}");
                self.deps.push(Dependency { from, to: to.at, kind: Kind::Wire, place, asks, tells, delayed, cyclic: false });
            }
        }
    }

    /// `names` are the ids of all operators by name.
    fn parameters(&mut self, g: &Graph, e: &mut Reader, to: &Dependent, names: &HashMap<&str, &str>) {
        for (p, d) in to.node.params.iter().filter(|p| p.0 == UNDER || !p.0.starts_with('@')) {
            match d {
                Driver::KeepObserved => e.unknown.push(format!("par.{p}: set by hand")),
                Driver::Opaque { .. } => e.unknown.push(format!("par.{p}: opaque")),
                Driver::Expression { source, .. } if source != "channel" && source != "td-expr" => {
                    e.unknown.push(format!("par.{p}: free expression"));
                }
                _ => {}
            }
            let Some((kind, mut sources)) = reads(d, names) else { continue };
            if kind == Kind::Text {
                sources.retain(|id| *id != to.node.id);
            }
            let delayed = kind == Kind::Reference && to.late.iter().any(|d| d.params.contains(p));
            let (asks, tells) = match p.as_str() {
                // Whether a component cooks because of the one above it is not known.
                UNDER => (Tri::Maybe, Tri::Maybe),
                _ if to.through => (Tri::No, Tri::No),
                _ => e.reference(p, kind, delayed),
            };
            let mut seen = BTreeSet::new();
            for s in sources.into_iter().filter(|s| seen.insert(*s)) {
                let from = self.source(g, s);
                self.deps.push(Dependency { from, to: to.at, kind, place: format!("par.{p}"), asks, tells, delayed, cyclic: false });
            }
        }
    }
}

/// What a scenario or the program says about the switches of an operator, and whether a component around it may not cook. A component
/// passes bypass on to everything in it.
fn switches(g: &Graph, r: &Reading, x: &Node) -> (Flags, bool) {
    let on =
        |n: &Node, flag: &str, v: bool| matches!(n.params.get(&format!("{FLAG}{flag}")), Some(Driver::Constant { value }) if *value == v);
    let own = |n: &Node| r.flags.get(&n.id).copied().unwrap_or_else(|| Flags { lock: on(n, "lock", true), bypass: on(n, "bypass", true) });
    let around: Vec<&Node> = std::iter::successors(container(&x.id), |c| container(c)).filter_map(|c| g.node(c)).collect();
    let mut flags = own(x);
    flags.bypass |= around.iter().any(|c| own(c).bypass);
    (flags, around.iter().any(|c| on(c, "allowCooking", false)))
}

/// Ids of the operators that a parameter reads, and how. `names` are the ids of all operators by name.
fn reads<'a>(d: &'a Driver, names: &HashMap<&str, &'a str>) -> Option<(Kind, Vec<&'a str>)> {
    let kind = match d {
        Driver::Reference { .. } | Driver::References { .. } => Kind::Reference,
        Driver::Expression { .. } => Kind::Expression,
        Driver::Bind { .. } => Kind::Bind,
        Driver::Export { .. } => Kind::Export,
        Driver::Constant { value: Value::String(s) } => {
            let last = s.split_whitespace().filter_map(|w| w.rsplit('/').next());
            return Some((Kind::Text, last.filter_map(|w| names.get(w).copied()).collect()));
        }
        Driver::Constant { .. } | Driver::Opaque { .. } | Driver::KeepObserved | Driver::ResetToDefault => return None,
    };
    Some((kind, d.sources()))
}
