//! Reports about a simulated network: who asks, who cooks and why, what is open.
use crate::contract::{Contract, Contracts, Domain, Effects, Level, SCHEDULING, State, Transfer};
use crate::network::{Dependency, Network, text};
use crate::simulate::{Range, Reason, Run, Track};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use tdc_ir::graph::Graph;
use tdc_ir::kernel::cook::Tri;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// Something certainly asks for it.
    Required,
    /// Whether something asks depends on an open fact.
    Possible,
    /// Nothing that the model knows asks for it.
    Unreachable,
}

pub fn need(t: &Track) -> Need {
    match (t.asked.min, t.asked.max) {
        (0, 0) => Need::Unreachable,
        (0, _) => Need::Possible,
        _ => Need::Required,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub id: String,
    pub class: String,
    pub need: Need,
    pub cooks: Range,
    pub in_last_frame: &'static str,
    /// Requests served from the last result.
    pub reused: Range,
    /// Frames with a reason to cook in which nothing asked.
    pub waiting: Range,
    pub reasons: BTreeMap<Reason, u64>,
    pub evidence: Level,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub samples_at_most: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    pub kind: &'static str,
    pub operators: Vec<String>,
    pub cooks: Range,
    pub why: &'static str,
}

pub fn rows(r: &Run) -> Vec<Row> {
    r.inside()
        .map(|(_, o, t)| Row {
            id: o.id.clone(),
            class: o.class.clone(),
            need: need(t),
            cooks: t.cooks,
            in_last_frame: text(t.last),
            reused: t.reused,
            waiting: t.waiting,
            reasons: t.reasons(),
            evidence: o.level,
            open: o.unknown.clone(),
            samples_at_most: (t.samples > 0.0).then_some(t.samples),
        })
        .collect()
}

fn ids(n: &Network, v: impl IntoIterator<Item = usize>) -> Vec<String> {
    v.into_iter().map(|i| n.ops[i].id.clone()).collect()
}

fn edge(n: &Network, d: &Dependency) -> Value {
    let mut v = json!(d);
    v["from"] = json!(n.ops[d.from].id);
    v["to"] = json!(n.ops[d.to].id);
    v
}

/// Work that a different program might avoid. Hints for a person; nothing is rewritten.
pub fn candidates(r: &Run, start: &Graph) -> Vec<Candidate> {
    let n = &r.network;
    let mut v = vec![];
    // Equal operators with equal inputs that both cook.
    let mut same: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for x in &start.nodes {
        let i = n.index[&x.id];
        let (o, t) = (&n.ops[i], &r.tracks[i]);
        if o.state == Some(State::None) && o.effects == Some(Effects::None) && t.cooks.min > 0 {
            same.entry(json!([x.class, x.inputs, x.params, x.content]).to_string()).or_default().push(i);
        }
    }
    for g in same.into_values().filter(|g| g.len() > 1) {
        let cooks = Range::sum(g[1..].iter().map(|i| r.tracks[*i].cooks));
        v.push(Candidate {
            kind: "duplicate",
            operators: ids(n, g),
            cooks,
            why: "equal class, inputs and parameters, no state and no effects",
        });
    }
    // Time sliced operators that keep computing although nothing before them changes.
    let mut before: Vec<Vec<usize>> = vec![vec![]; n.ops.len()];
    for d in n.deps.iter().filter(|d| !d.delayed) {
        before[d.to].push(d.from);
    }
    for (i, o, t) in r.inside() {
        let quiet = !before[i].is_empty() && before[i].iter().all(|b| !n.ops[*b].external && r.tracks[*b].cooks.max <= 1);
        if o.moving == Tri::Yes && o.standing == Tri::No && quiet && t.cooks.min > 1 {
            let why = "it cooks every frame of the timeline, but what it reads does not change; its result may settle";
            v.push(Candidate { kind: "settled_input", operators: vec![o.id.clone()], cooks: t.cooks, why });
        }
    }
    // Cooks that only a request of the operator itself explains.
    for (i, o, t) in r.inside() {
        let read = n.deps.iter().any(|d| d.from == i);
        if o.demand == Tri::Yes && !read && !r.roots.contains(&i) && t.cooks.min > 0 && o.effects == Some(Effects::None) {
            let why = "it asks for itself every frame, nothing reads it and it has no effect outside";
            v.push(Candidate { kind: "unread", operators: vec![o.id.clone()], cooks: t.cooks, why });
        }
    }
    v
}

/// Crossings between processors.
fn boundaries(n: &Network) -> Vec<Value> {
    let mut v = vec![];
    for d in &n.deps {
        let (a, b) = (&n.ops[d.from], &n.ops[d.to]);
        let (Some(x), Some(y)) = (a.domain, b.domain) else { continue };
        if x == y || a.external {
            continue;
        }
        let mut row =
            json!({"from": a.id, "to": b.id, "place": d.place, "direction": if x == Domain::Gpu { "gpu_to_cpu" } else { "cpu_to_gpu" }});
        if x == Domain::Gpu {
            // Reading one number of a parameter is no copy of the data, so only classes that say so get an answer.
            row["wait"] = json!(match b.transfer {
                Some(Transfer::Immediate) => "the CPU waits for the GPU in the same frame",
                Some(Transfer::NextFrame) => "no wait, the data is one frame old",
                Some(Transfer::None) => "none described",
                _ => "unknown",
            });
        }
        v.push(row);
    }
    v
}

/// Sentences about what the prediction takes for granted.
fn assumptions(r: &Run, c: &Contracts, build: &str) -> Vec<String> {
    let mut v = vec!["operators that are not in this graph and read its results are not known, so their requests are missing".to_string()];
    if r.roots.is_empty() {
        v.push("nothing is displayed: the graph has no output operator or the scenario hides it, so only operators that ask for themselves cook; name one with --root".into());
    } else if r.scenario.outputs {
        v.push("every public output of the program is displayed in every frame".into());
    }
    if c.cap(build) < Level::Documented {
        v.push(format!(
            "the contracts describe build {}, the graph is for {build}; their documented facts count as inferred",
            c.builds.join(", ")
        ));
    }
    let ports: Vec<&str> = r
        .inside()
        .filter(|(_, o, _)| c.of(&o.class, &o.family).interface.is_some() && !r.scenario.inputs.contains_key(&o.id))
        .map(|(_, o, _)| o.id.as_str())
        .collect();
    if !ports.is_empty() {
        v.push(format!(
            "nobody said whether new data arrives at {} every frame; say it with --input ID=live or ID=still",
            ports.join(", ")
        ));
    }
    let code: Vec<&str> = r.inside().filter(|(_, o, _)| o.effects == Some(Effects::Code)).map(|(_, o, _)| o.id.as_str()).collect();
    if !code.is_empty() {
        v.push(format!("the code in {} changes no other operator; the ranges do not cover it if it does", code.join(", ")));
    }
    let sliced = r.inside().any(|(_, o, _)| o.sliced != Tri::No);
    if sliced {
        v.push("operators without a set rate produce one sample per frame of the timeline".into());
    }
    v
}

/// Inferred facts that the prediction uses, by class. Each one is a question for a measurement.
pub fn to_validate(r: &Run, c: &Contracts) -> BTreeMap<String, Vec<String>> {
    let classes: BTreeSet<(&str, &str)> = r.inside().map(|(_, o, _)| (o.class.as_str(), o.family.as_str())).collect();
    let mut v: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (class, family) in classes {
        let k = c.of(class, family);
        for (p, (l, e)) in Contract::PROPERTIES.iter().zip(k.levels()) {
            if SCHEDULING.contains(p) && l == Level::Inferred && !matches!(*p, "through" | "delayed" | "demand") {
                let rule = e.iter().filter_map(|i| c.evidence.get(i)?.rule.clone()).next();
                v.entry(format!("{p}: {}", rule.unwrap_or_else(|| "conclusion from a general sentence of the help".into())))
                    .or_default()
                    .push(class.into());
            }
        }
    }
    v
}

pub fn summary(r: &Run) -> Value {
    let mut needs = BTreeMap::from([("required", 0), ("possible", 0), ("unreachable", 0)]);
    let mut levels: BTreeMap<Level, usize> = BTreeMap::new();
    for (_, o, t) in r.inside() {
        let k = match need(t) {
            Need::Required => "required",
            Need::Possible => "possible",
            Need::Unreachable => "unreachable",
        };
        *needs.get_mut(k).expect("listed") += 1;
        *levels.entry(o.level).or_default() += 1;
    }
    let idle = r.inside().filter(|(_, _, t)| t.cooks.max == 0).count();
    let once = r.inside().filter(|(_, _, t)| t.cooks.max == 1).count();
    json!({
        "operators": r.inside().count(),
        "dependencies": r.network.deps.len(),
        "frames": r.scenario.frames,
        "cooks": r.total(),
        "cooks_in_last_frame": r.steady(),
        "never_cooked": idle,
        "cooked_at_most_once": once,
        "requests_served_from_the_last_result": Range::sum(r.inside().map(|(_, _, t)| t.reused)),
        "need": needs,
        "operators_by_evidence": levels,
    })
}

pub fn model(r: &Run, c: &Contracts, build: &str) -> Value {
    json!({
        "status": "prediction of an offline model, not an observation of TouchDesigner",
        "contracts": c.name, "revision": c.revision, "sha256": c.sha256, "contract_builds": c.builds, "graph_build": build, "trust": r.trust,
    })
}

/// Complete report. `strict` is the same scenario with documented facts only.
pub fn report(r: &Run, strict: Option<&Run>, c: &Contracts, start: &Graph) -> Value {
    let n = &r.network;
    let mut s = summary(r);
    if let Some(x) = strict {
        s["cooks_with_documented_facts_only"] = json!(x.total());
    }
    let branches: Vec<Value> = n
        .deps
        .iter()
        .filter(|d| !d.delayed && d.asks != Tri::Yes && !n.ops[d.to].through && n.ops[d.to].runs != Tri::No)
        .map(|d| json!({"from": n.ops[d.from].id, "to": n.ops[d.to].id, "place": d.place, "asked": text(d.asks)}))
        .collect();
    let temporal: Vec<Value> = n.late.iter().map(|k| edge(n, &n.deps[*k])).collect();
    let barriers: Vec<Value> = r
        .inside()
        .filter(|(_, o, _)| o.selective)
        .map(|(_, o, t)| json!({"id": o.id, "cooks": t.cooks, "cooks_without_news_for_readers": t.held, "news_in_general": text(o.emits)}))
        .collect();
    let unknown: Vec<Value> = r
        .inside()
        .filter(|(_, o, _)| !o.unknown.is_empty())
        .map(|(_, o, _)| json!({"id": o.id, "class": o.class, "open": o.unknown}))
        .collect();
    let requests: Vec<String> = ids(n, r.inside().filter(|(_, o, _)| o.demand != Tri::No).map(|(i, _, _)| i));
    json!({
        "model": model(r, c, &start.build),
        "scenario": r.scenario,
        "summary": s,
        "roots": {"asked_from_outside": ids(n, r.roots.iter().copied()), "asking_for_themselves": requests},
        "operators": rows(r),
        "branches_not_certainly_asked": branches,
        "previous_frame": temporal,
        "keeping_state": ids(n, r.inside().filter(|(_, o, _)| o.state == Some(State::Kept)).map(|(i, _, _)| i)),
        "cycles_within_a_frame": n.cycles.iter().map(|m| ids(n, m.iter().copied())).collect::<Vec<_>>(),
        "change_barriers": barriers,
        "processor_boundaries": boundaries(n),
        "redundancy_candidates": candidates(r, start),
        "outside": ids(n, n.ops.iter().enumerate().filter(|(_, o)| o.external).map(|(i, _)| i)),
        "unknown": unknown,
        "assumptions": assumptions(r, c, &start.build),
        "to_validate": to_validate(r, c),
    })
}

/// Shortest way from an operator to something that asks from outside. `sure`: over certain requests only.
fn way(r: &Run, from: usize, sure: bool) -> Option<Vec<usize>> {
    let n = &r.network;
    let mut readers: Vec<Vec<usize>> = vec![vec![]; n.ops.len()];
    for d in &n.deps {
        if d.asks == Tri::Yes || (!sure && d.asks == Tri::Maybe) {
            readers[d.from].push(d.to);
        }
    }
    let mut back = vec![usize::MAX; n.ops.len()];
    back[from] = from;
    let mut queue = VecDeque::from([from]);
    while let Some(i) = queue.pop_front() {
        let own = n.ops[i].demand;
        if r.roots.contains(&i) || own == Tri::Yes || (!sure && own == Tri::Maybe) {
            let mut v = vec![i];
            while *v.last().expect("not empty") != from {
                v.push(back[*v.last().expect("not empty")]);
            }
            v.reverse();
            return Some(v);
        }
        for &t in &readers[i] {
            if back[t] == usize::MAX {
                back[t] = i;
                queue.push_back(t);
            }
        }
    }
    None
}

/// Why one operator is expected to cook, or not.
pub fn explain(r: &Run, id: &str, c: &Contracts, start: &Graph) -> Option<Value> {
    let n = &r.network;
    let i = *n.index.get(id)?;
    let (o, t) = (&n.ops[i], &r.tracks[i]);
    let frames = r.scenario.frames;
    let mut why = vec![];
    let path = way(r, i, true).map(|w| (w, "certain")).or_else(|| way(r, i, false).map(|w| (w, "possible")));
    match &path {
        _ if o.flags.lock => why.push("It is locked, so it keeps its result and does not cook.".to_string()),
        _ if o.through => why.push("It is bypassed: it hands its first input on and does not cook.".into()),
        _ if o.runs == Tri::No => why.push("Its cooking is switched off.".into()),
        None => why
            .push("Nothing asks for it: no reader, output, viewer or own request leads to it. Without a request it does not cook.".into()),
        Some((w, sure)) => {
            let end = *w.last().expect("not empty");
            let who = if r.roots.contains(&end) { "is displayed or viewed" } else { "asks for itself" };
            let names = ids(n, w.iter().copied()).join(" <- ");
            why.push(if w.len() == 1 {
                format!("It {who} ({sure} request).")
            } else {
                format!("A {sure} request reaches it: {names}, which {who}.")
            });
        }
    }
    let kinds: Vec<String> = t.reasons().iter().map(|(k, v)| format!("{} {v}x", json!(k).as_str().unwrap_or_default())).collect();
    if t.cooks.max > 0 {
        why.push(format!("It cooks {} to {} times in {frames} frames. Reasons present: {}.", t.cooks.min, t.cooks.max, kinds.join(", ")));
    } else if t.waiting.max > 0 {
        why.push(format!("It has had a reason to cook in {} frames, and the reason waits for a request.", t.waiting.max));
    }
    if t.reused.max > 0 {
        why.push(format!("In {} to {} requests it had nothing new to do and its last result was used.", t.reused.min, t.reused.max));
    }
    if t.held.max > 0 {
        why.push(format!("{} of its cooks changed nothing, so readers got no reason to cook.", t.held.max));
    }
    if !o.unknown.is_empty() {
        why.push(format!("Open: {}. Therefore the numbers are a range.", o.unknown.join(", ")));
    }
    let k = c.of(&o.class, &o.family);
    let facts: BTreeMap<&str, Value> = Contract::PROPERTIES
        .iter()
        .zip(k.levels())
        .map(|(p, (l, e))| {
            let shown: Vec<Value> = e.iter().filter_map(|i| c.evidence.get(i)).map(|e| json!(e)).collect();
            (*p, json!({"level": l, "evidence": shown}))
        })
        .collect();
    let side = |f: &dyn Fn(&Dependency) -> bool| n.deps.iter().filter(|d| f(d)).map(|d| edge(n, d)).collect::<Vec<_>>();
    let spans: Vec<Value> = t.trace.iter().take(20).map(|s| json!([s.first, s.last, text(s.cook)])).collect();
    Some(json!({
        "model": model(r, c, &start.build),
        "operator": rows(r).into_iter().find(|x| x.id == id),
        "why": why,
        "asked_through": path.map(|(w, sure)| json!({"certainty": sure, "path": ids(n, w)})),
        "reads": side(&|d| d.to == i),
        "read_by": side(&|d| d.from == i),
        "behavior": {"own_reason_while_playing": text(o.moving), "own_reason_while_paused": text(o.standing), "asks_for_itself": text(o.demand),
            "state": o.state, "effects": o.effects, "domain": o.domain, "transfer": o.transfer, "time_sliced": text(o.sliced)},
        "facts": facts,
        "cooked_in_frames": spans,
    }))
}

/// Differences between two builds of one program under the same scenario.
pub fn compare(a: (&str, &Run), b: (&str, &Run)) -> Value {
    let get = |r: &Run| -> BTreeMap<String, Range> { r.inside().map(|(_, o, t)| (o.id.clone(), t.cooks)).collect() };
    let (x, y) = (get(a.1), get(b.1));
    let only = |p: &BTreeMap<String, Range>, q: &BTreeMap<String, Range>| -> BTreeMap<String, Range> {
        p.iter().filter(|(k, _)| !q.contains_key(*k)).map(|(k, v)| (k.clone(), *v)).collect()
    };
    let changed: BTreeMap<&String, Value> =
        x.iter().filter_map(|(k, v)| y.get(k).filter(|w| *w != v).map(|w| (k, json!({a.0: v, b.0: w})))).collect();
    json!({
        a.0: summary(a.1), b.0: summary(b.1),
        format!("only_in_{}", a.0): only(&x, &y),
        format!("only_in_{}", b.0): only(&y, &x),
        "different_cook_counts": changed,
        "note": "counts of predicted cooks. An operator can cost more or less per cook, so this is not a statement about speed",
    })
}
