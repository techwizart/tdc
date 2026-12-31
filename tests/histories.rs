//! Generated edit histories against an independent reference model of synchronization.
//! The oracle below is written from specification sections 12.1 to 12.3 and shares no code with `crates/`.
//! `cargo test --release --test suite histories:: -- --ignored --nocapture` runs the extended target.
use crate::common::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestError, TestRng, TestRunner};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::graph::{Driver, Graph, Node, Wire};
use tdl::sync::{Choice, Decisions};

const NODES: u8 = 4;
const FIELDS: [&str; 3] = ["cross", "sx", "sy"];
const MAX_ACTIONS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Pick {
    Source,
    Live,
    Pin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Act {
    AuthorSet(u8, usize, u8),
    AuthorFree(u8, usize),
    AuthorWire(u8, usize, Option<u8>),
    AuthorAdd(u8),
    AuthorDrop(u8),
    LiveSet(u8, usize, u8),
    LiveWire(u8, usize, Option<u8>),
    LiveDelete(u8),
    /// Both sides change the same field, or the same slot, before the next synchronization.
    BothSet(u8, usize, u8, u8),
    BothWire(u8, usize, Option<u8>, Option<u8>),
    /// The user's own operator: a value and an optional use of a managed operator.
    LiveOwn(u8, Option<u8>),
    Pin(u8, usize),
    Release(u8, usize),
    /// Pull, plan, modeled apply, read-back. Conflicts get this answer.
    Sync(Pick),
    /// Pull without answers. Nothing may change.
    DryRun,
    Restart,
}

fn action() -> impl Strategy<Value = Act> {
    let (n, f, v) = (0..NODES, 0..FIELDS.len(), 0u8..4);
    let src = proptest::option::of(0..NODES);
    let pick = prop_oneof![Just(Pick::Source), Just(Pick::Live), Just(Pick::Pin)];
    prop_oneof![
        4 => (n.clone(), f.clone(), v.clone()).prop_map(|(a, b, c)| Act::AuthorSet(a, b, c)),
        1 => (n.clone(), f.clone()).prop_map(|(a, b)| Act::AuthorFree(a, b)),
        2 => (n.clone(), 0..2usize, src.clone()).prop_map(|(a, b, c)| Act::AuthorWire(a, b, c)),
        2 => n.clone().prop_map(Act::AuthorAdd),
        1 => n.clone().prop_map(Act::AuthorDrop),
        4 => (n.clone(), f.clone(), v.clone()).prop_map(|(a, b, c)| Act::LiveSet(a, b, c)),
        2 => (n.clone(), 0..2usize, src.clone()).prop_map(|(a, b, c)| Act::LiveWire(a, b, c)),
        1 => n.clone().prop_map(Act::LiveDelete),
        5 => (n.clone(), f.clone(), v.clone(), v.clone()).prop_map(|(a, b, c, d)| Act::BothSet(a, b, c, d)),
        2 => (n.clone(), 0..2usize, src.clone(), src.clone()).prop_map(|(a, b, c, d)| Act::BothWire(a, b, c, d)),
        2 => (v, src).prop_map(|(a, b)| Act::LiveOwn(a, b)),
        1 => (n.clone(), f.clone()).prop_map(|(a, b)| Act::Pin(a, b)),
        1 => (n, f).prop_map(|(a, b)| Act::Release(a, b)),
        5 => pick.prop_map(Act::Sync),
        1 => Just(Act::DryRun),
        1 => Just(Act::Restart),
    ]
}

/// Most histories start from a confirmed network, so that later edits meet managed fields.
fn history() -> impl Strategy<Value = Vec<Act>> {
    let start = (proptest::bool::weighted(0.8), proptest::collection::vec(0u8..4, 12));
    (start, proptest::collection::vec(action(), 1..=MAX_ACTIONS)).prop_map(|((full, values), acts)| {
        let mut v = vec![];
        if full {
            for n in 0..NODES {
                v.push(Act::AuthorAdd(n));
                v.extend((0..3).map(|f| Act::AuthorSet(n, f, values[usize::from(n) * 3 + f])));
                v.push(Act::AuthorWire(n, 0, n.checked_sub(1)));
            }
            v.push(Act::Sync(Pick::Source));
        }
        v.extend(acts);
        v
    })
}

// ---- reference model ----

/// Program side of a node: controlled fields and both input slots.
#[derive(Clone, Debug, Default, PartialEq)]
struct Want {
    f: [Option<u8>; 3],
    w: [Option<u8>; 2],
}

/// Host side of a node. `None` is the default value.
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    f: [Option<u8>; 3],
    w: [Option<u8>; 2],
}

#[derive(Clone, Debug, Default)]
struct Model {
    program: BTreeMap<u8, Want>,
    /// Program, host state and overrides (true = pinned) at the last confirmation.
    old: BTreeMap<u8, Want>,
    seen: BTreeMap<u8, Seen>,
    over: BTreeMap<(u8, String), bool>,
    tombs: BTreeSet<u8>,
    live: BTreeMap<u8, Seen>,
    own: (u8, Option<u8>),
}

/// Outcome for one value: the result and whether an override remains, or a conflict.
fn decide(
    a0: Option<u8>,
    a1: Option<u8>,
    b: Option<u8>,
    l: Option<u8>,
    over: Option<bool>,
    pick: Option<Pick>,
) -> Option<(Option<u8>, Option<bool>)> {
    let author_moved = a1 != a0;
    let live_moved = l != b;
    let answer = || match pick {
        Some(Pick::Source) => Some((a1, None)),
        Some(Pick::Live) => Some((l, (l != a1).then_some(false))),
        Some(Pick::Pin) => Some((l, Some(true))),
        None => None,
    };
    match (over, author_moved, live_moved) {
        (Some(true), _, false) => Some((b, Some(true))),
        (Some(true), _, true) => answer(),
        // The program caught up with the manual value.
        (Some(false), true, _) if a1 == l => Some((l, None)),
        (Some(false), true, _) => answer(),
        (Some(false), false, _) => Some((l, (l != a1).then_some(false))),
        (None, _, _) => {
            // Without an override the confirmed value is what the program last asked for,
            // except right after a release, when the program takes the field back.
            match (a1 == b, l == b) {
                (_, true) => Some((a1, None)),
                (true, false) => Some((l, Some(false))),
                (false, false) if a1 == l => Some((l, None)),
                _ => answer(),
            }
        }
    }
}

enum Expected {
    Conflicts(BTreeSet<String>),
    /// The merged graph is inconsistent, or a deletion is not allowed.
    Refused,
    Done(Box<Model>),
}

fn slot_name(i: usize) -> String {
    format!("in.{i}")
}
fn field_name(i: usize) -> String {
    format!("par.{}", FIELDS[i])
}

impl Model {
    fn sync(&self, pick: Option<Pick>) -> Expected {
        let mut out = self.clone();
        let mut bad = BTreeSet::new();
        (out.over, out.tombs) = (BTreeMap::new(), BTreeSet::new());
        let mut result: BTreeMap<u8, Seen> = BTreeMap::new();
        // What a person deleted: a part of it comes back, because the program changed it and this answer takes the program.
        let gone = |n: &u8| !self.live.contains_key(n) && (self.seen.contains_key(n) || self.tombs.contains(n));
        let back = |n: &u8| gone(n) && pick == Some(Pick::Source) && self.old.get(n) != self.program.get(n);
        for (n, want) in &self.program {
            let mut fresh = Seen { f: want.f, w: want.w };
            let same = self.old.get(n) == Some(want);
            if back(n) {
                // It comes without the wires from what stays deleted.
                for i in 0..2 {
                    if want.w[i].is_some_and(|s| gone(&s) && !back(&s)) {
                        fresh.w[i] = None;
                        out.over.insert((*n, slot_name(i)), false);
                    }
                }
            }
            match (self.live.get(n), self.seen.get(n)) {
                (Some(l), Some(b)) => {
                    let was = &self.old[n];
                    let mut r = l.clone();
                    for i in 0..3 {
                        let Some(a) = want.f[i] else {
                            // What the program had set, and nobody touched since, goes back to the default.
                            let ours = was.f[i].is_some() && b.f[i] == was.f[i] && !self.over.contains_key(&(*n, field_name(i)));
                            if ours && l.f[i] == b.f[i] {
                                r.f[i] = None;
                            }
                            continue;
                        };
                        let a0 = if was.f[i].is_some() { was.f[i] } else { b.f[i] };
                        let k = (*n, field_name(i));
                        match decide(a0, Some(a), b.f[i], l.f[i], self.over.get(&k).copied(), pick) {
                            Some((v, o)) => {
                                r.f[i] = v;
                                o.map(|o| out.over.insert(k, o));
                            }
                            None => {
                                bad.insert(format!("main/n{n}#{}", k.1));
                            }
                        }
                    }
                    for i in 0..2 {
                        let k = (*n, slot_name(i));
                        // A wire that only the deletion took returns with its source.
                        let taken = l.w[i] == was.w[i] || l.w[i].is_none() && was.w[i].is_some_and(|s| gone(&s));
                        if want.w[i].is_some_and(|s| back(&s)) && taken && self.over.get(&k) != Some(&true) {
                            r.w[i] = want.w[i];
                            continue;
                        }
                        match decide(was.w[i], want.w[i], b.w[i], l.w[i], self.over.get(&k).copied(), pick) {
                            Some((v, o)) => {
                                r.w[i] = v;
                                o.map(|o| out.over.insert(k, o));
                            }
                            None => {
                                bad.insert(format!("main/n{n}#{}", k.1));
                            }
                        }
                    }
                    result.insert(*n, r);
                }
                // Deleted by hand, now or before an earlier confirmation.
                (None, Some(_)) => match pick {
                    _ if same => {
                        out.tombs.insert(*n);
                    }
                    Some(Pick::Live) => {
                        out.tombs.insert(*n);
                    }
                    Some(Pick::Source) => {
                        result.insert(*n, fresh);
                    }
                    _ => {
                        bad.insert(format!("main/n{n}"));
                    }
                },
                (None, None) if self.tombs.contains(n) => match pick {
                    _ if same => {
                        out.tombs.insert(*n);
                    }
                    Some(Pick::Live) => {
                        out.tombs.insert(*n);
                    }
                    Some(Pick::Source) => {
                        result.insert(*n, fresh);
                    }
                    _ => {
                        bad.insert(format!("main/n{n}"));
                    }
                },
                _ => {
                    result.insert(*n, fresh);
                }
            }
        }
        let mut deleted = vec![];
        for n in self.old.keys().filter(|n| !self.program.contains_key(n) && !self.tombs.contains(n)) {
            let (Some(l), Some(b)) = (self.live.get(n), self.seen.get(n)) else { continue };
            if l != b && pick != Some(Pick::Source) {
                bad.insert(format!("main/n{n}"));
            } else {
                deleted.push(*n);
            }
        }
        if !bad.is_empty() {
            return Expected::Conflicts(bad);
        }
        let dangling = result.values().flat_map(|r| r.w.iter().flatten()).any(|s| !result.contains_key(s));
        if dangling || deleted.iter().any(|d| self.own.1 == Some(*d)) {
            return Expected::Refused;
        }
        out.old = self.program.clone();
        out.seen = result.clone();
        out.live = result;
        Expected::Done(Box::new(out))
    }
}

// ---- system under test ----

fn build(p: &BTreeMap<u8, Want>, like: &Graph) -> Graph {
    let nodes = p
        .iter()
        .map(|(n, w)| Node {
            id: format!("main/n{n}"),
            name: format!("n{n}"),
            class: "crossTOP".into(),
            family: "TOP".into(),
            state_id: None,
            position: [0, 0],
            inputs: w.w.iter().map(|s| s.map(|s| Wire { src: format!("main/n{s}"), out: 0 })).collect(),
            params: w
                .f
                .iter()
                .enumerate()
                .filter_map(|(i, v)| Some((FIELDS[i].to_string(), Driver::Constant { value: json!(v.as_ref().copied()?) })))
                .collect(),
            content: None,
            after: vec![],
            effects: vec![],
        })
        .collect();
    let t = measured();
    Graph { nodes, outputs: vec![], target: t.fingerprint(), build: t.catalog.build.clone(), ..like.clone() }
}

fn observe(w: &World) -> (BTreeMap<u8, Seen>, (u8, Option<u8>)) {
    let index = |s: &str| s.strip_prefix('n').and_then(|x| x.parse().ok());
    let mut own = (0, None);
    let mut m = BTreeMap::new();
    for o in &w.live.objects {
        let wire = |i: usize| o.inputs.get(i).and_then(|v| v["src"].as_str()).and_then(index);
        let value = |k: &str| o.params.get(k).and_then(|v| v["value"].as_f64()).map(|x| x as u8);
        match index(&o.name) {
            Some(n) => {
                m.insert(n, Seen { f: FIELDS.map(value), w: [wire(0), wire(1)] });
            }
            None => own = (value("sx").unwrap_or(0), wire(0)),
        }
    }
    (m, own)
}

#[derive(Default, Debug, Serialize)]
struct Tally {
    histories: usize,
    actions: usize,
    syncs: usize,
    applied: usize,
    conflicts: usize,
    refused: usize,
    restarts: usize,
    writes: usize,
}

fn run(acts: &[Act], like: &Graph, tally: &mut Tally) -> Result<(), String> {
    let mut m = Model::default();
    // The model knows the inputs by their numbers, so it needs the build that told them.
    let mut w = World::on(measured(), &build(&m.program, like), false);
    let own = json!({"name": "mine", "class": "crossTOP", "handle": "u0"});
    w.live.objects.push(serde_json::from_value(own).unwrap());
    w.base = tdl::sync::Base::confirm(&w.base.author.clone(), &Default::default(), &w.live, w.t);
    tally.histories += 1;
    // A joint edit is an author edit followed by a manual one.
    let acts: Vec<Act> = acts
        .iter()
        .flat_map(|a| match *a {
            Act::BothSet(n, f, x, y) => vec![Act::AuthorSet(n, f, x), Act::LiveSet(n, f, y)],
            Act::BothWire(n, i, x, y) => vec![Act::AuthorWire(n, i, x), Act::LiveWire(n, i, y)],
            ref a => vec![a.clone()],
        })
        .collect();
    for (step, act) in acts.iter().enumerate() {
        tally.actions += 1;
        let fail = |e: String| Err(format!("step {step} {act:?}: {e}"));
        match act {
            Act::BothSet(..) | Act::BothWire(..) => unreachable!("split above"),
            Act::AuthorSet(n, f, v) => {
                if let Some(x) = m.program.get_mut(n) {
                    x.f[*f] = Some(*v);
                }
            }
            Act::AuthorFree(n, f) => {
                if let Some(x) = m.program.get_mut(n) {
                    x.f[*f] = None;
                }
            }
            Act::AuthorWire(n, i, s) => {
                // Wires point to lower numbers, so programs stay acyclic and closed.
                if s.is_none_or(|s| s < *n && m.program.contains_key(&s))
                    && let Some(x) = m.program.get_mut(n)
                {
                    x.w[*i] = *s;
                }
            }
            Act::AuthorAdd(n) => {
                m.program.entry(*n).or_default();
            }
            Act::AuthorDrop(n) => {
                m.program.remove(n);
                for x in m.program.values_mut() {
                    x.w.iter_mut().filter(|s| **s == Some(*n)).for_each(|s| *s = None);
                }
            }
            Act::LiveSet(n, f, v) => {
                if let Some(x) = m.live.get_mut(n) {
                    x.f[*f] = Some(*v);
                    w.edit(&format!("main/n{n}"), FIELDS[*f], f64::from(*v));
                }
            }
            Act::LiveWire(n, i, s) => {
                if s.is_none_or(|s| s < *n && m.live.contains_key(&s))
                    && let Some(x) = m.live.get_mut(n)
                {
                    x.w[*i] = *s;
                    let o = w.object(&format!("main/n{n}"));
                    // Hosts do not report trailing empty slots.
                    o.inputs = x.w.iter().map(|s| s.map_or(Value::Null, |s| json!({"src": format!("n{s}"), "out": 0}))).collect();
                    while o.inputs.last().is_some_and(Value::is_null) {
                        o.inputs.pop();
                    }
                }
            }
            Act::LiveDelete(n) => {
                if m.live.remove(n).is_some() {
                    let name = format!("n{n}");
                    m.live.values_mut().flat_map(|x| x.w.iter_mut()).filter(|s| **s == Some(*n)).for_each(|s| *s = None);
                    if m.own.1 == Some(*n) {
                        m.own.1 = None;
                    }
                    w.live.objects.retain(|o| o.name != name);
                    for o in &mut w.live.objects {
                        o.inputs.iter_mut().filter(|x| x["src"] == json!(name)).for_each(|x| *x = Value::Null);
                        while o.inputs.last().is_some_and(Value::is_null) {
                            o.inputs.pop();
                        }
                    }
                }
            }
            Act::LiveOwn(v, s) => {
                let s = s.filter(|s| m.live.contains_key(s));
                m.own = (*v, s);
                let o = w.live.objects.iter_mut().find(|o| o.name == "mine").unwrap();
                o.params.insert("sx".into(), json!({"mode": "constant", "value": v}));
                o.inputs = s.map(|s| json!({"src": format!("n{s}"), "out": 0})).into_iter().collect();
            }
            Act::Pin(n, f) => {
                let k = field_name(*f);
                if let (Some(b), true) = (m.seen.get(n), m.old.get(n).is_some_and(|a| a.f[*f].is_some())) {
                    m.over.insert((*n, k.clone()), true);
                    w.base.overrides.set(&format!("main/n{n}"), &k, json!({"mode": "constant", "value": b.f[*f]}), true);
                }
            }
            Act::Release(n, f) => {
                let k = field_name(*f);
                let had = m.over.remove(&(*n, k.clone())).is_some();
                if w.base.overrides.release(&format!("main/n{n}"), &k) != had {
                    return fail("override bookkeeping differs".into());
                }
            }
            Act::Restart => {
                tally.restarts += 1;
                w.live.session += "'";
                for o in &mut w.live.objects {
                    o.handle = o.handle.as_ref().map(|h| h.clone() + "'");
                }
                w.base = w.base.rebind(&w.live, &Default::default()).map_err(|e| e.to_string())?;
            }
            Act::DryRun | Act::Sync(_) => {
                tally.syncs += 1;
                let g = build(&m.program, like);
                let pick = if let Act::Sync(p) = act { Some(*p) } else { None };
                let before = (w.live.clone(), w.base.clone());
                let mut decisions = Decisions::new();
                // First without answers: the conflict set itself has to agree.
                let merged = tdl::sync::merge(&w.base, &g, &w.live, &decisions, w.t).map_err(|e| e.to_string())?;
                let got: BTreeSet<String> = merged.conflicts.iter().filter(|c| c.reason != "invalid_result").map(|c| c.address()).collect();
                let want = match m.sync(None) {
                    Expected::Conflicts(c) => c,
                    _ => BTreeSet::new(),
                };
                if got != want {
                    return fail(format!("conflicts {got:?}, expected {want:?}"));
                }
                tally.conflicts += got.len();
                if pick.is_none() {
                    continue;
                }
                for a in got {
                    decisions.insert(
                        a,
                        match pick {
                            Some(Pick::Source) => Choice::Source,
                            Some(Pick::Live) => Choice::Live,
                            _ => Choice::Pin,
                        },
                    );
                }
                match (w.sync(&g, &decisions), m.sync(pick)) {
                    (Ok(p), Expected::Done(next)) => {
                        tally.applied += 1;
                        tally.writes += p.operations.len();
                        m = *next;
                        let over: BTreeMap<(u8, String), bool> = w
                            .base
                            .overrides
                            .fields
                            .iter()
                            .flat_map(|(id, f)| {
                                f.iter().map(|(k, o)| ((id.trim_start_matches("main/n").parse().unwrap(), k.clone()), o.pin))
                            })
                            .collect();
                        if over != m.over {
                            return fail(format!("overrides {over:?}, expected {:?}", m.over));
                        }
                        let tombs: BTreeSet<u8> =
                            w.base.overrides.tombstones.iter().map(|t| t.trim_start_matches("main/n").parse().unwrap()).collect();
                        if tombs != m.tombs {
                            return fail(format!("tombstones {tombs:?}, expected {:?}", m.tombs));
                        }
                    }
                    (Err(e), Expected::Conflicts(_) | Expected::Refused) => {
                        tally.refused += 1;
                        if !["E510", "E731"].contains(&e.code.as_str()) {
                            return fail(format!("unexpected refusal {e}"));
                        }
                        if (&w.live, &w.base) != (&before.0, &before.1) {
                            return fail("a refused synchronization changed something".into());
                        }
                    }
                    (Ok(_), Expected::Conflicts(c)) => return fail(format!("applied in spite of conflicts {c:?}")),
                    (Ok(_), Expected::Refused) => return fail("applied an inconsistent result".into()),
                    (Err(e), Expected::Done(_)) => return fail(format!("refused: {e}")),
                }
            }
        }
        let (live, own) = observe(&w);
        if live != m.live {
            return fail(format!("host {live:?}, expected {:?}", m.live));
        }
        if own != m.own {
            return fail(format!("the user's operator changed: {own:?}, expected {:?}", m.own));
        }
    }
    Ok(())
}

fn seed() -> [u8; 32] {
    let n: u64 = std::env::var("TDL_HISTORY_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(33_550);
    let mut s = [0; 32];
    s[..8].copy_from_slice(&n.to_le_bytes());
    s
}

fn campaign(cases: u32) {
    let like = graph(&read("examples/offline/stage.tdl"));
    let tally = std::cell::RefCell::new(Tally::default());
    let config = Config { cases, max_shrink_iters: 3_000, failure_persistence: None, ..Config::default() };
    let mut r = TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &seed()));
    let got = r.run(&history(), |acts| {
        let mut t = tally.borrow_mut();
        run(&acts, &like, &mut t).map_err(TestCaseError::fail)
    });
    let t = tally.into_inner();
    println!(
        "{}",
        json!({"seed": u64::from_le_bytes(seed()[..8].try_into().unwrap()), "cases": cases, "max_actions": MAX_ACTIONS, "nodes": NODES, "fields": 3, "slots": 2, "failures": usize::from(got.is_err()), "tally": t})
    );
    if let Err(TestError::Fail(why, acts)) = got {
        // Save this list under tests/fixtures/histories/ to keep it as a regression.
        panic!("{why}\nminimal history: {}", serde_json::to_string(&acts).unwrap());
    }
    got.unwrap();
    // The campaign is only evidence if it reaches the outcomes it is about.
    let n = cases as usize;
    assert!(
        t.histories >= n && t.applied >= n && t.conflicts >= n / 2 && t.refused >= n / 20 && t.restarts >= n / 4,
        "weak coverage: {t:?}"
    );
}

#[test]
fn histories_agree_with_the_reference_model() {
    campaign(400);
}

#[test]
#[ignore = "extended target: at least 10,000 histories"]
fn extended_histories() {
    campaign(std::env::var("TDL_HISTORIES").ok().and_then(|s| s.parse().ok()).unwrap_or(20_000));
}

/// Minimized failures of earlier versions.
#[test]
fn saved_histories_stay_fixed() {
    let like = graph(&read("examples/offline/stage.tdl"));
    let mut n = 0;
    for f in std::fs::read_dir(root().join("tests/fixtures/histories")).unwrap() {
        let path = f.unwrap().path();
        let acts: Vec<Act> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        run(&acts, &like, &mut Tally::default()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        n += 1;
    }
    assert!(n > 0);
}
