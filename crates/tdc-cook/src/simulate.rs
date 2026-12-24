//! Frame by frame scheduling of a network. Values and cost play no part here.
use crate::contract::{Contracts, Level};
use crate::network::{Kind, Network, Reading, text};
use crate::scenario::{Scenario, What};
use crate::values::Values;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_ir::graph::{Driver, Graph};
use tdc_ir::kernel::cook::{Point, Tri, both, demand, either, in_order, left, pass};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Res, err};

/// Why an operator has something to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// It has no result yet.
    First,
    Time,
    Wire,
    Reference,
    Expression,
    Export,
    Bind,
    Text,
    /// Result of the previous frame.
    Delayed,
    Parameter,
    Flag,
    Forced,
    /// Nobody can say that there is none.
    Open,
}

pub const REASONS: [Reason; 13] = [
    Reason::First,
    Reason::Time,
    Reason::Wire,
    Reason::Reference,
    Reason::Expression,
    Reason::Export,
    Reason::Bind,
    Reason::Text,
    Reason::Delayed,
    Reason::Parameter,
    Reason::Flag,
    Reason::Forced,
    Reason::Open,
];

fn bit(r: Reason) -> u16 {
    1 << r as u16
}

impl From<Kind> for Reason {
    fn from(k: Kind) -> Reason {
        match k {
            Kind::Wire => Reason::Wire,
            Kind::Reference => Reason::Reference,
            Kind::Expression => Reason::Expression,
            Kind::Export => Reason::Export,
            Kind::Bind => Reason::Bind,
            Kind::Text => Reason::Text,
        }
    }
}

/// Number of cooks: at least and at most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Range {
    pub min: u64,
    pub max: u64,
}

impl Range {
    fn add(&mut self, t: Tri) {
        self.min += u64::from(t == Tri::Yes);
        self.max += u64::from(t != Tri::No);
    }

    pub fn sum(v: impl IntoIterator<Item = Range>) -> Range {
        v.into_iter().fold(Range::default(), |a, b| Range { min: a.min + b.min, max: a.max + b.max })
    }
}

/// Frames `first..=last` with the same answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: u64,
    pub last: u64,
    pub cook: Tri,
}

/// What happened to one operator.
#[derive(Clone, Debug)]
pub struct Track {
    pub cooks: Range,
    /// Frames in which something asked for it.
    pub asked: Range,
    /// Requests that were served from the last result.
    pub reused: Range,
    /// Frames in which it had a reason but nothing asked.
    pub waiting: Range,
    /// Reasons that were present when it cooked. One cook can have several.
    pub reasons: [u64; REASONS.len()],
    pub trace: Vec<Span>,
    /// Samples that a time sliced operator computed, at most.
    pub samples: f64,
    /// Cook in the last frame.
    pub last: Tri,
    /// Cooks whose result could not be a reason for readers.
    pub held: Range,
    pending: Tri,
    why: u16,
    /// Value that readers last saw. Nothing if it is not certain.
    seen: Option<u32>,
}

impl Track {
    fn new() -> Track {
        let none = Range::default();
        Track {
            cooks: none,
            asked: none,
            reused: none,
            waiting: none,
            reasons: [0; REASONS.len()],
            trace: vec![],
            samples: 0.0,
            last: Tri::No,
            held: none,
            pending: Tri::Yes,
            why: bit(Reason::First),
            seen: None,
        }
    }

    fn due(&mut self, t: Tri, r: Reason) {
        if t != Tri::No {
            self.pending = either(self.pending, t);
            self.why |= bit(r);
        }
    }

    pub fn reasons(&self) -> BTreeMap<Reason, u64> {
        REASONS.iter().zip(self.reasons).filter(|(_, n)| *n > 0).map(|(r, n)| (*r, n)).collect()
    }
}

pub struct Run {
    pub graph: Graph,
    pub scenario: Scenario,
    pub trust: Level,
    /// State after the last frame.
    pub network: Network,
    pub tracks: Vec<Track>,
    /// Cooks of the operators of the network, by frame.
    pub frames: Vec<Range>,
    /// Operators that are asked from outside after the last frame.
    pub roots: Vec<usize>,
}

/// Runs a scenario. Equal arguments give equal results.
pub fn run(graph: &Graph, target: &Target, contracts: &Contracts, scenario: &Scenario, trust: Level) -> Res<Run> {
    scenario.check()?;
    let known = |id: &String| graph.node(id).is_some();
    if let Some(id) = scenario.names().find(|id| !known(id)) {
        return err("E801", format!("the scenario names `{id}`, which is not an operator of this graph"));
    }
    let mut graph = graph.clone();
    let (mut flags, mut cooking) = (scenario.flags.clone(), scenario.cooking);
    let build = |g: &Graph, flags: &BTreeMap<_, _>, cooking: bool| {
        Network::build(g, &Reading { contracts, trust, assume: &scenario.assume, flags, inputs: &scenario.inputs, cooking })
    };
    let mut net = build(&graph, &flags, cooking);
    let mut values = Values::of(&graph, target, &net);
    let mut tracks: Vec<Track> = net.ops.iter().map(|_| Track::new()).collect();
    let mut viewers: Vec<&String> = scenario.viewers.iter().collect();
    let mut events: Vec<&crate::scenario::Event> = scenario.events.iter().collect();
    events.sort_by_key(|e| (e.frame, e.pass));
    let mut events = events.into_iter().peekable();
    // Reasons that dependencies on the previous frame bring.
    let mut arriving: Vec<Tri> = vec![Tri::No; net.ops.len()];
    let mut playing = true;
    let mut frames = Vec::with_capacity(scenario.frames as usize);
    let limit = contracts.rules.get("slice_limit_ms").and_then(|f| f.is.as_ref()?.as_f64()).unwrap_or(f64::INFINITY) / 1000.0;

    for frame in 0..scenario.frames {
        let mut total = Range::default();
        let mut step = 1;
        let mut today = vec![Tri::No; net.ops.len()];
        let mut next = vec![Tri::No; net.ops.len()];
        let mut number = 0;
        loop {
            let mut requests: Vec<String> = vec![];
            let mut changed = false;
            while let Some(e) = events.next_if(|e| e.frame == frame && e.pass == number) {
                match &e.what {
                    What::Set { id, param, value } => {
                        let i = net.index[id];
                        let x = graph.nodes.iter_mut().find(|x| x.id == *id).expect("checked above");
                        let new = Driver::Constant { value: value.clone() };
                        if x.params.get(param) != Some(&new) {
                            x.params.insert(param.clone(), new);
                            tracks[i].due(Tri::Yes, Reason::Parameter);
                            changed = true;
                        }
                    }
                    What::Touch(id) => tracks[net.index[id]].due(Tri::Yes, Reason::Parameter),
                    What::Request(id) => requests.push(id.clone()),
                    What::Force(id) => {
                        tracks[net.index[id]].due(Tri::Yes, Reason::Forced);
                        requests.push(id.clone());
                    }
                    What::Viewer { id, on } => {
                        viewers.retain(|v| *v != id);
                        if *on {
                            viewers.push(id);
                        }
                    }
                    What::Flags { id, flags: f } => {
                        if flags.insert(id.clone(), *f).unwrap_or_default() != *f {
                            // What readers see changes with the flag.
                            tracks[net.index[id]].due(Tri::Yes, Reason::Flag);
                            changed = true;
                        }
                    }
                    What::Cooking(on) => {
                        changed |= cooking != *on;
                        cooking = *on;
                    }
                    What::Play(on) => playing = *on,
                    What::Skip(n) => step = 1 + n,
                }
            }
            if changed {
                let old = std::mem::replace(&mut net, build(&graph, &flags, cooking));
                values = Values::of(&graph, target, &net);
                // A parameter that stops reading something outside removes that operator from the network.
                let place = |i: &crate::network::Operator| old.index.get(&i.id).copied();
                tracks = net.ops.iter().map(|o| place(o).map_or_else(Track::new, |i| tracks[i].clone())).collect();
                for v in [&mut arriving, &mut today, &mut next] {
                    *v = net.ops.iter().map(|o| place(o).map_or(Tri::No, |i| v[i])).collect();
                }
            }
            if number == 0 {
                for (i, o) in net.ops.iter().enumerate() {
                    let t = if playing { o.moving } else { o.standing };
                    tracks[i].due(t, if t == Tri::Maybe { Reason::Open } else { Reason::Time });
                    tracks[i].due(arriving[i], Reason::Delayed);
                }
            }

            let mut own = vec![Tri::No; net.ops.len()];
            if number == 0 {
                for i in outside(&net, &graph, scenario, &viewers) {
                    own[net.position[i]] = Tri::Yes;
                }
                for (i, o) in net.ops.iter().enumerate() {
                    let p = net.position[i];
                    own[p] = either(own[p], o.demand);
                }
            }
            for id in &requests {
                own[net.position[net.index[id]]] = Tri::Yes;
            }
            let wanted = settle(&net, own)?;
            total = Range::sum([total, one_pass(&mut net, &mut tracks, &wanted, &values, &mut today, &mut next)]);
            // Later passes exist only for events.
            match events.peek().filter(|e| e.frame == frame) {
                Some(e) => number = e.pass,
                None => break,
            }
        }
        for (i, t) in tracks.iter_mut().enumerate() {
            t.last = today[i];
            match t.trace.last_mut() {
                Some(s) if s.cook == today[i] && s.last + 1 == frame => s.last = frame,
                _ if today[i] == Tri::No => {}
                _ => t.trace.push(Span { first: frame, last: frame, cook: today[i] }),
            }
            let o = &net.ops[i];
            if o.sliced != Tri::No && today[i] != Tri::No && !o.external && o.family == "CHOP" {
                let seconds = if playing { (step as f64 / scenario.fps).min(limit) } else { 0.0 };
                t.samples += (seconds * o.rate.unwrap_or(scenario.fps)).round();
            }
        }
        arriving = next;
        frames.push(total);
    }
    let roots = outside(&net, &graph, scenario, &viewers);
    Ok(Run { graph, scenario: scenario.clone(), trust, network: net, tracks, frames, roots })
}

/// Operators that somebody looks at.
fn outside(n: &Network, g: &Graph, s: &Scenario, viewers: &[&String]) -> Vec<usize> {
    let shown = g.outputs.iter().filter(|_| s.outputs).flat_map(|(_, w)| w.iter().map(|w| &w.src));
    let mut v: Vec<usize> = shown.chain(&s.roots).chain(viewers.iter().copied()).filter_map(|id| n.index.get(id).copied()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Demand by position. Requests along delayed and cyclic dependencies are added until nothing changes.
fn settle(n: &Network, mut own: Vec<Tri>) -> Res<Vec<Tri>> {
    if !in_order(own.len(), &n.links) {
        return err("E470", "the cook model could not order the dependencies");
    }
    loop {
        let d = demand(own.len(), &n.links, &own);
        let mut more = false;
        for k in &n.late {
            let x = &n.deps[*k];
            let (from, v) = (n.position[x.from], both(d[n.position[x.to]], x.asks));
            if v > own[from] && v > d[from] {
                own[from] = v;
                more = true;
            }
        }
        // Every round raises a demand, so this ends.
        if !more {
            return Ok(d);
        }
    }
}

/// One pass of the kernel, and the bookkeeping around it.
fn one_pass(n: &mut Network, tracks: &mut [Track], wanted: &[Tri], values: &Values, today: &mut [Tri], next: &mut [Tri]) -> Range {
    let points: Vec<Point> = n
        .order
        .iter()
        .enumerate()
        .map(|(p, &i)| {
            let (o, t) = (&n.ops[i], &tracks[i]);
            let emits = match (o.selective, values.get(&o.id), t.seen) {
                (true, Some(a), Some(b)) => {
                    if a == b {
                        Tri::No
                    } else {
                        Tri::Yes
                    }
                }
                _ => o.emits,
            };
            Point { wanted: wanted[p], runs: o.runs, emits, pending: t.pending, through: o.through }
        })
        .collect();
    let r = pass(&n.links, &points);
    for (l, k) in n.links.iter().zip(&n.behind) {
        let d = &n.deps[*k];
        if both(r.sent[l.from], l.tells) != Tri::No {
            tracks[d.to].why |= bit(d.kind.into());
        }
    }
    for k in &n.late {
        let d = &n.deps[*k];
        next[d.to] = either(next[d.to], both(r.sent[n.position[d.from]], d.tells));
    }
    let mut total = Range::default();
    for (p, &i) in n.order.iter().enumerate() {
        let (cook, due, t) = (r.cook[p], r.due[p], &mut tracks[i]);
        t.asked.add(wanted[p]);
        t.cooks.add(cook);
        // Both parts of a range must hold: something certainly asked, and there was certainly nothing to do.
        let idle = match due {
            Tri::No => Tri::Yes,
            Tri::Maybe => Tri::Maybe,
            Tri::Yes => Tri::No,
        };
        t.reused.add(both(wanted[p], idle));
        let alone = match wanted[p] {
            Tri::No => Tri::Yes,
            Tri::Maybe => Tri::Maybe,
            Tri::Yes => Tri::No,
        };
        if !points[p].through {
            t.waiting.add(both(due, alone));
        }
        if cook != Tri::No {
            for (k, r) in REASONS.iter().enumerate() {
                t.reasons[k] += u64::from(t.why & bit(*r) != 0);
            }
            if points[p].emits == Tri::No {
                t.held.add(cook);
            }
            let now = values.get(&n.ops[i].id);
            t.seen = if cook == Tri::Yes || t.seen == now { now } else { None };
        }
        if cook == Tri::Yes || points[p].through {
            t.why = 0;
        }
        t.pending = left(&points[p], due, cook);
        today[i] = either(today[i], cook);
        if !n.ops[i].external {
            total.add(cook);
        }
    }
    total
}

impl Run {
    /// Operators of the network, without those outside.
    pub fn inside(&self) -> impl Iterator<Item = (usize, &crate::network::Operator, &Track)> {
        self.network.ops.iter().zip(&self.tracks).enumerate().filter(|(_, (o, _))| !o.external).map(|(i, (o, t))| (i, o, t))
    }

    pub fn total(&self) -> Range {
        Range::sum(self.inside().map(|(_, _, t)| t.cooks))
    }

    /// Cooks in the last frame.
    pub fn steady(&self) -> Range {
        self.frames.last().copied().unwrap_or_default()
    }

    /// Everything that a later comparison with a real build needs.
    pub fn fixture(&self, name: &str, contracts: &Contracts, start: &Graph) -> Value {
        let ops: BTreeMap<&str, Value> = self
            .inside()
            .map(|(_, o, t)| {
                let spans: Vec<Value> = t.trace.iter().map(|s| json!([s.first, s.last, text(s.cook)])).collect();
                (o.id.as_str(), json!({"cooks": t.cooks, "trace": spans}))
            })
            .collect();
        json!({
            "format": "tdl.cook-fixture/1",
            "name": name,
            "evidence": "prediction of the offline model, never observed",
            "contracts": {"name": contracts.name, "revision": contracts.revision, "sha256": contracts.sha256},
            "trust": self.trust,
            "graph": start,
            "scenario": self.scenario,
            "predicted": {"total": self.total(), "operators": ops},
        })
    }
}
