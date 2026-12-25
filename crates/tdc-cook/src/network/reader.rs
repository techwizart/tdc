//! What the contracts say about one operator with its parameters.
use super::{Kind, Operator, Reading};
use crate::contract::{
    Contract, Delayed, Demand, Domain, Effects, Fact, Flag, Found, InputRule, Inputs, Level, Output, Slice, State, Time, Transfer,
};
use crate::scenario::Arrival;
use serde_json::Value;
use tdc_ir::graph::{Driver, Graph, Node};
use tdc_ir::kernel::cook::{Tri, both};

/// One answer for several possible values.
pub(super) fn agree(v: impl IntoIterator<Item = Tri>) -> Tri {
    let mut v = v.into_iter();
    let first = v.next().unwrap_or(Tri::Maybe);
    if v.all(|x| x == first) { first } else { Tri::Maybe }
}

pub(super) struct Reader<'a> {
    r: &'a Reading<'a>,
    c: Contract,
    cap: Level,
    node: &'a Node,
    /// Weakest evidence among the facts that decided something so far.
    pub(super) level: Level,
    /// Facts that stayed open so far.
    pub(super) unknown: Vec<String>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(g: &Graph, r: &'a Reading<'a>, node: &'a Node) -> Reader<'a> {
        let c = r.contracts.of(&node.class, &node.family);
        Reader { r, c, cap: r.contracts.cap(&g.build), node, level: Level::ExperimentallyVerified, unknown: vec![] }
    }

    /// Value of a parameter, or nothing if something drives it or no source says what it is.
    fn param(&self, p: &str) -> (Option<Value>, Level) {
        match self.node.params.get(p) {
            Some(Driver::Constant { value }) => (Some(value.clone()), Level::ExperimentallyVerified),
            Some(Driver::ResetToDefault) | None => {
                if let Some(v) = self.r.assume.get(&format!("{}.{p}", self.node.class)) {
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

    /// A rule of the scheduler. One that is not trusted makes a dependency possible, not certain.
    pub(super) fn rule(&self, name: &str) -> Tri {
        match self.r.contracts.rules.get(name) {
            Some(f) if f.level.min(self.cap) >= self.r.trust => Tri::Yes,
            _ => Tri::Maybe,
        }
    }

    /// Reasons of its own to cook.
    pub(super) fn reasons(&mut self, o: &mut Operator) {
        let time = self.c.time.clone();
        o.moving = self.decide("time", &time, |t| match t {
            Time::Never => Tri::No,
            Time::Timeline | Time::Always => Tri::Yes,
            Time::Unknown => Tri::Maybe,
        });
        o.standing = agree(self.find(&time).options.iter().map(|t| match t {
            Time::Never | Time::Timeline => Tri::No,
            Time::Always => Tri::Yes,
            Time::Unknown => Tri::Maybe,
        }));
        if let Some(a) = self.r.inputs.get(&self.node.id) {
            let t = if *a == Arrival::Live { Tri::Yes } else { Tri::No };
            (o.moving, o.standing) = (t, t);
            self.unknown.retain(|u| u != "time");
            self.level = Level::Inferred;
        }
    }

    /// Whether it cooks on request, asks for itself, or only hands its input on. `still`: it may not cook.
    pub(super) fn requests(&mut self, o: &mut Operator, still: bool, bypass: bool) {
        o.runs = self.decide("runs", &self.c.runs.clone(), flag);
        let (keep, noted) = (self.level, self.unknown.len());
        o.demand = self.decide("demand", &self.c.demand.clone(), |d| match d {
            Demand::None => Tri::No,
            Demand::EveryFrame => Tri::Yes,
            Demand::Unknown => Tri::Maybe,
        });
        let through = self.decide("through", &self.c.through.clone(), flag);
        if self.find(&self.c.through).options.is_empty() {
            self.unknown.retain(|u| u != "through");
        }
        // The silence of the help about these two is the normal case. It is an assumption of the whole model.
        if self.unknown.len() <= noted {
            self.level = keep;
        }
        o.through = !still && (bypass || through == Tri::Yes);
        if through == Tri::Maybe && self.c.through.is_some() && !o.through && self.unknown.iter().any(|u| u == "through") {
            o.runs = both(o.runs, Tri::Maybe);
        }
    }

    /// What a cook means for readers.
    pub(super) fn output(&mut self, o: &mut Operator) {
        let output = self.c.output.clone();
        let options = self.find(&output).options;
        o.selective = options.contains(&Output::Change);
        o.emits = self.decide("output", &output, |v| match v {
            Output::Cook => Tri::Yes,
            Output::Change | Output::Unknown => Tri::Maybe,
        });
        if o.selective && options.len() == 1 {
            self.unknown.retain(|u| u != "output");
        }
    }

    /// Facts that do not decide when it cooks.
    pub(super) fn nature(&self, o: &mut Operator) {
        o.state = self.describe(&self.c.state, State::Unknown);
        o.effects = self.describe(&self.c.effects, Effects::Unknown);
        o.domain = self.describe(&self.c.domain, Domain::Unknown);
        o.transfer = self.describe(&self.c.transfer, Transfer::Unknown);
        o.sliced = agree(self.find(&self.c.slice).options.iter().map(|s| match s {
            Slice::Whole => Tri::No,
            Slice::Sliced => Tri::Yes,
            Slice::Unknown => Tri::Maybe,
        }));
        o.rate = match self.node.params.get("rate") {
            Some(Driver::Constant { value }) => value.as_f64().filter(|v| v.is_finite() && *v > 0.0),
            _ => None,
        };
    }

    /// What it reads from the previous frame: every possible answer.
    pub(super) fn delayed(&self) -> Vec<Delayed> {
        let late = self.find(&self.c.delayed).options;
        if late.is_empty() { vec![Delayed::default()] } else { late }
    }

    /// Whether a parameter passes requests and reasons between the operators that it names and this one.
    pub(super) fn reference(&self, p: &str, kind: Kind, delayed: bool) -> (Tri, Tri) {
        let name = format!("{kind:?}").to_lowercase();
        let asks = if delayed { Tri::Maybe } else { self.rule(&format!("request.{name}")) };
        let asks = match self.c.references.get(p) {
            Some(f) => both(asks, agree(self.find(&Some(f.clone())).options.iter().map(flag))),
            None => asks,
        };
        (asks, self.rule(&format!("reason.{name}")))
    }

    /// Which of `n` inputs are asked.
    pub(super) fn slots(&mut self, n: usize) -> Vec<Tri> {
        let v = self.find(&self.c.inputs);
        let answers: Vec<Vec<Tri>> = v.options.iter().map(|o| self.asked(o, n)).collect();
        let r: Vec<Tri> = (0..n).map(|i| agree(answers.iter().map(|a| a[i]))).collect();
        if n > 0 {
            self.level = self.level.min(v.level);
        }
        if r.contains(&Tri::Maybe) {
            self.unknown.push("inputs".into());
        }
        r
    }

    /// Which of `n` inputs are asked according to one possible answer of the contract.
    fn asked(&self, o: &Inputs, n: usize) -> Vec<Tri> {
        let (index, blend) = match o {
            Inputs::Rule(InputRule::All) => return vec![Tri::Yes; n],
            Inputs::Rule(InputRule::IndexedByFirst) => {
                return (0..n).map(|i| if i == 0 || n == 2 { Tri::Yes } else { Tri::Maybe }).collect();
            }
            Inputs::Rule(InputRule::Weighted | InputRule::Unknown) => return vec![Tri::Maybe; n],
            Inputs::Index { .. } if n == 1 => return vec![Tri::Yes],
            Inputs::Index { index, blend } => (index, *blend),
        };
        match self.param(index).0.as_ref().and_then(Value::as_f64) {
            Some(x) if x >= 0.0 && x < n as f64 => {
                let at = x.floor() as usize;
                let second = blend && x.fract() > 0.0;
                (0..n).map(|i| if i == at || second && i == at + 1 { Tri::Yes } else { Tri::No }).collect()
            }
            // Beyond the last input the operator may clamp or start over.
            _ => vec![Tri::Maybe; n],
        }
    }
}

fn flag(f: &Flag) -> Tri {
    match f {
        Flag::Yes => Tri::Yes,
        Flag::No => Tri::No,
        Flag::Unknown => Tri::Maybe,
    }
}
