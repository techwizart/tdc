//! The offline cook model. These tests check the model against its own rules and against the wording of the help.
//! None of them is evidence about TouchDesigner.
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use tdl::cook::contract::{Contracts, InputRule, Inputs, Level, Time};
use tdl::cook::scenario::Scenario;
use tdl::cook::simulate::{Range, Reason, Run, Track, run};
use tdl::cook::{Tri, analyze};
use tdl::graph::Graph;

const FILE: &str = "schemas/cook/offline.json";

fn contracts() -> &'static Contracts {
    static C: OnceLock<Contracts> = OnceLock::new();
    C.get_or_init(|| ok(Contracts::parse(&read(FILE))))
}

/// Native graph from rows `(id, class, inputs, parameters)`. An input is an id, or empty for a gap. A parameter is a
/// constant, or an object that describes another driver.
fn net(rows: &[(&str, &str, &[&str], Value)], outputs: &[&str]) -> Graph {
    let nodes: Vec<Value> = rows
        .iter()
        .map(|(id, class, inputs, params)| {
            let family = &target().catalog.classes[*class].family;
            let wires: Vec<Value> = inputs.iter().map(|i| if i.is_empty() { Value::Null } else { json!({"src": i, "out": 0}) }).collect();
            let params: BTreeMap<&String, Value> = params
                .as_object()
                .expect("parameters")
                .iter()
                .map(|(k, v)| (k, if v.is_object() { v.clone() } else { json!({"mode": "constant", "value": v}) }))
                .collect();
            json!({"id": id, "name": id, "class": class, "family": family, "position": [0, 0], "inputs": wires, "params": params})
        })
        .collect();
    let outputs: Vec<Value> = outputs.iter().map(|o| json!([o, [{"src": o, "out": 0}]])).collect();
    serde_json::from_value(json!({
        "format": "tdl.native/1", "target": "t", "build": "2025.33550", "root": ROOT, "module": "m", "patch": "main", "policy": "open",
        "nodes": nodes, "outputs": outputs,
    }))
    .expect("graph")
}

fn channel(from: &str) -> Value {
    json!({"mode": "expression", "expr": format!("op('{from}')[0]"), "reads": [from], "source": "channel"})
}

fn to(id: &str) -> Value {
    json!({"mode": "reference", "target": id})
}

fn scene(v: Value) -> Scenario {
    ok(Scenario::parse(&v.to_string()))
}

fn play(g: &Graph, s: Value) -> Run {
    ok(run(g, target(), contracts(), &scene(s), Level::Inferred))
}

fn track<'a>(r: &'a Run, id: &str) -> &'a Track {
    &r.tracks[r.network.index[id]]
}

fn cooks(r: &Run, id: &str) -> (u64, u64) {
    let c = track(r, id).cooks;
    (c.min, c.max)
}

fn all(r: &Run) -> BTreeMap<String, (u64, u64)> {
    r.inside().map(|(_, o, t)| (o.id.clone(), (t.cooks.min, t.cooks.max))).collect()
}

fn at(r: &Run, id: &str) -> Vec<(u64, u64)> {
    track(r, id).trace.iter().map(|s| (s.first, s.last)).collect()
}

// ---- contracts

#[test]
fn a_level_needs_its_evidence() {
    let good: Value = serde_json::from_str(&read(FILE)).unwrap();
    let reject = |f: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        f(&mut v);
        code(Contracts::parse(&v.to_string()))
    };
    assert!(Contracts::parse(&good.to_string()).is_ok());
    // An inferred fact cannot become documented by changing a word, and nothing offline is verified.
    assert_eq!(reject(&|v| v["behaviors"]["still"]["time"]["level"] = json!("documented")), "E801");
    assert_eq!(reject(&|v| v["classes"]["renderTOP"]["time"]["level"] = json!("experimentally_verified")), "E801");
    assert_eq!(reject(&|v| v["classes"]["renderTOP"]["time"]["evidence"] = json!(["nowhere"])), "E801");
    assert_eq!(reject(&|v| v["classes"]["renderTOP"]["is"] = json!(["nothing"])), "E801");
    assert_eq!(reject(&|v| v["classes"]["renderTOP"]["tiem"] = json!({})), "E801");
    assert_eq!(reject(&|v| v["format"] = json!("tdl.cook/9")), "E801");
}

#[test]
fn coverage_counts_every_class_and_claims_no_measurement() {
    let c = contracts().coverage(&target().catalog);
    let n = target().catalog.classes.len();
    assert_eq!(c.classes, n);
    for (p, x) in &c.properties {
        assert_eq!(x.unknown + x.inferred + x.documented + x.experimentally_verified, n, "{p}");
        assert_eq!(x.experimentally_verified, 0, "{p}");
    }
    assert_eq!(c.scheduling.unknown, c.open.len());
    // Saying "unknown" is no knowledge, whatever sentence stands next to it.
    let said: Value = serde_json::from_str(&read(FILE)).unwrap();
    for (class, k) in said["classes"].as_object().unwrap() {
        for (p, f) in k.as_object().unwrap() {
            assert!(f["is"] != "unknown" || f["level"] == "unknown", "{class}.{p}");
        }
    }
    assert!(c.scheduling.inferred * 10 > n * 6, "{:?}", c.scheduling);
    for class in contracts().classes.keys() {
        assert!(target().catalog.classes.contains_key(class), "{class}");
    }
    // Everything that lowering builds can be scheduled. The model never sees the operators at the borders of components: `Graph::direct`
    // takes them out, because they only pass on what they get.
    let border = |k: &str| k.starts_with("enter ") || k.starts_with("leave ");
    for (_, rule) in target().adapters.lowering.iter().filter(|r| !border(r.0)) {
        assert!(!c.open.contains_key(&rule.class), "{}", rule.class);
    }
}

#[test]
fn documentation_of_another_build_is_only_a_hint() {
    let mut g = net(&[("a", "constantCHOP", &[], json!({})), ("b", "mathCHOP", &["a"], json!({}))], &["b"]);
    assert_eq!(play(&g, json!({})).network.ops[0].level, Level::Documented);
    g.build = "2030.1".into();
    let r = play(&g, json!({}));
    assert_eq!((r.network.ops[0].level, cooks(&r, "b")), (Level::Inferred, (1, 1)));
    let strict = ok(run(&g, target(), contracts(), &Scenario::default(), Level::Documented));
    assert_eq!(cooks(&strict, "b"), (0, 60));
    assert!(analyze::report(&r, None, contracts(), &g)["assumptions"].to_string().contains("2030.1"));
}

// ---- requests and reasons

fn chain() -> Graph {
    net(
        &[
            ("a", "constantCHOP", &[], json!({"const0value": 1.0})),
            ("b", "mathCHOP", &["a"], json!({"gain": 2.0})),
            ("c", "nullCHOP", &["b"], json!({})),
            ("side", "mathCHOP", &["a"], json!({})),
        ],
        &["c"],
    )
}

#[test]
fn a_result_is_used_until_something_changes() {
    let r = play(&chain(), json!({"frames": 30, "events": [{"frame": 10, "set": {"id": "b", "param": "gain", "value": 3.0}}]}));
    assert_eq!(at(&r, "a"), [(0, 0)]);
    assert_eq!(at(&r, "b"), [(0, 0), (10, 10)]);
    assert_eq!(at(&r, "c"), [(0, 0), (10, 10)]);
    assert_eq!(track(&r, "c").reused, Range { min: 28, max: 28 });
    assert_eq!(track(&r, "b").reasons(), BTreeMap::from([(Reason::First, 1), (Reason::Wire, 1), (Reason::Parameter, 1)]));
}

#[test]
fn setting_the_same_value_is_no_change() {
    let r = play(&chain(), json!({"events": [{"frame": 10, "set": {"id": "b", "param": "gain", "value": 2.0}}]}));
    assert_eq!(cooks(&r, "b"), (1, 1));
}

#[test]
fn a_reason_waits_for_a_request() {
    let e = json!({"frames": 20, "events": [
        {"frame": 5, "touch": "side"}, {"frame": 9, "request": "side"}, {"frame": 12, "request": "side"}]});
    let r = play(&chain(), e);
    assert_eq!(at(&r, "side"), [(9, 9)]);
    assert_eq!(track(&r, "side").waiting.min, 9);
    let r = play(&chain(), json!({"frames": 20, "outputs": false}));
    assert!(all(&r).values().all(|c| *c == (0, 0)));
    assert!(r.inside().all(|(_, _, t)| analyze::need(t) == analyze::Need::Unreachable));
}

#[test]
fn shared_operators_cook_once_per_frame() {
    let g = net(
        &[
            ("t", "lfoCHOP", &[], json!({})),
            ("m", "mathCHOP", &["t"], json!({})),
            ("x", "mathCHOP", &["m"], json!({})),
            ("y", "mathCHOP", &["m", "x"], json!({})),
            ("z", "mathCHOP", &["m", "x", "y"], json!({})),
        ],
        &["x", "y", "z"],
    );
    let r = play(&g, json!({"frames": 10, "viewers": ["m", "x"]}));
    assert!(all(&r).values().all(|c| *c == (10, 10)));
}

#[test]
fn a_second_request_in_a_frame_finds_nothing_new() {
    let twice = json!({"frames": 5, "outputs": false, "events": [
        {"frame": 2, "request": "c"}, {"frame": 2, "pass": 1, "request": "c"},
        {"frame": 3, "pass": 1, "set": {"id": "a", "param": "const0value", "value": 4.0}}, {"frame": 3, "pass": 1, "request": "c"}]});
    let r = play(&chain(), twice);
    assert_eq!((cooks(&r, "c"), at(&r, "c")), ((2, 2), vec![(2, 3)]));
    // A later pass serves only what it asks for itself. The displayed operator learns of the change in the next frame.
    let r = play(&chain(), json!({"frames": 6, "events": [{"frame": 3, "pass": 1, "touch": "a"}]}));
    assert_eq!(at(&r, "c"), [(0, 0), (4, 4)]);
    let forced = json!({"frames": 5, "outputs": false, "events": [{"frame": 2, "force": "c"}, {"frame": 2, "pass": 1, "force": "c"}]});
    let r = play(&chain(), forced);
    assert_eq!((cooks(&r, "c"), cooks(&r, "b")), ((2, 2), (1, 1)));
}

#[test]
fn references_expressions_and_exports_carry_requests_and_reasons() {
    let g = net(
        &[
            ("t", "lfoCHOP", &[], json!({})),
            ("s", "lfoCHOP", &[], json!({})),
            ("cam", "cameraCOMP", &[], json!({"tx": channel("t")})),
            ("geo", "geometryCOMP", &[], json!({"tx": {"mode": "export", "source": "s", "channel": 0}})),
            ("r", "renderTOP", &[], json!({"camera": to("cam"), "geometry": to("geo")})),
        ],
        &["r"],
    );
    let r = play(&g, json!({"frames": 10}));
    assert!(all(&r).values().all(|c| *c == (10, 10)), "{:?}", all(&r));
    assert_eq!(track(&r, "cam").reasons()[&Reason::Expression], 10);
    assert_eq!(track(&r, "geo").reasons()[&Reason::Export], 10);
    assert_eq!(track(&r, "r").reasons()[&Reason::Reference], 10);
    let r = play(&g, json!({"frames": 10, "outputs": false}));
    assert!(all(&r).values().all(|c| *c == (0, 0)));
}

// ---- conditional execution and barriers

fn switch(index: Value) -> Graph {
    net(
        &[
            ("p", "lfoCHOP", &[], json!({})),
            ("q", "lfoCHOP", &[], json!({})),
            ("i", "constantCHOP", &[], json!({})),
            ("s", "switchCHOP", &["p", "q"], json!({"index": index})),
            ("n", "nullCHOP", &["s"], json!({})),
        ],
        &["n"],
    )
}

#[test]
fn an_inactive_branch_does_not_cook() {
    let r = play(&switch(json!(0)), json!({"frames": 20, "events": [{"frame": 10, "set": {"id": "s", "param": "index", "value": 1}}]}));
    assert_eq!(at(&r, "p"), [(0, 9)]);
    assert_eq!(at(&r, "q"), [(10, 19)]);
    let v = analyze::report(&r, None, contracts(), &switch(json!(0)));
    assert_eq!(v["branches_not_certainly_asked"][0]["from"], "p");
}

#[test]
fn the_help_does_not_say_that_inactive_branches_rest() {
    let g = switch(json!(0));
    let strict = ok(run(&g, target(), contracts(), &scene(json!({"frames": 20})), Level::Documented));
    assert_eq!(cooks(&strict, "q"), (0, 20));
}

#[test]
fn an_open_index_gives_a_range() {
    let r = play(&switch(channel("i")), json!({"frames": 20}));
    assert_eq!((cooks(&r, "p"), cooks(&r, "q")), ((0, 20), (0, 20)));
    assert_eq!(cooks(&r, "i"), (1, 1));
    // Beyond the last input the operator may clamp or start over.
    let r = play(&switch(json!(7)), json!({"frames": 20}));
    assert_eq!((cooks(&r, "p"), cooks(&r, "q")), ((0, 20), (0, 20)));
}

fn barrier(cooktype: &str, source: &str) -> Graph {
    net(
        &[
            ("a", source, &[], if source == "constantCHOP" { json!({"const0value": 0.0}) } else { json!({}) }),
            ("m", "limitCHOP", &["a"], json!({"type": "clamp", "min": 0.0, "max": 1.0})),
            ("n", "nullCHOP", &["m"], json!({"cooktype": cooktype})),
            ("z", "mathCHOP", &["n"], json!({})),
        ],
        &["z"],
    )
}

#[test]
fn a_selective_null_stops_cooks_without_news() {
    let set = |f: u64, v: f64| json!({"frame": f, "set": {"id": "a", "param": "const0value", "value": v}});
    let s = json!({"frames": 40, "events": [set(5, 2.0), set(10, 3.0), set(15, 0.5), set(20, 0.25)]});
    let r = play(&barrier("selective", "constantCHOP"), s.clone());
    // 2 and 3 are both limited to 1.
    assert_eq!(at(&r, "n"), [(0, 0), (5, 5), (10, 10), (15, 15), (20, 20)]);
    assert_eq!(at(&r, "z"), [(0, 0), (5, 5), (15, 15), (20, 20)]);
    assert_eq!(track(&r, "n").held, Range { min: 1, max: 1 });
    let r = play(&barrier("auto", "constantCHOP"), s);
    assert_eq!(at(&r, "z"), [(0, 0), (5, 5), (10, 10), (15, 15), (20, 20)]);
    // Without values nobody can say whether something changed.
    let r = play(&barrier("selective", "lfoCHOP"), json!({"frames": 40}));
    assert_eq!((cooks(&r, "n"), cooks(&r, "z")), ((40, 40), (1, 40)));
}

#[test]
fn values_are_followed_only_through_fixed_operators_without_state() {
    let g = net(
        &[
            ("a", "constantCHOP", &[], json!({"const0value": 0.0})),
            ("l", "lagCHOP", &["a"], json!({"lag1": 0.5, "lag2": 0.5})),
            ("n", "nullCHOP", &["l"], json!({"cooktype": "selective"})),
            ("z", "mathCHOP", &["n"], json!({})),
        ],
        &["z"],
    );
    let run = |sliced: bool| {
        let e = json!([{"frame": 5, "set": {"id": "a", "param": "const0value", "value": 1.0}}]);
        let r = play(&g, json!({"frames": 20, "events": e, "assume": {"lagCHOP.timeslice": sliced}}));
        (cooks(&r, "l"), cooks(&r, "z"))
    };
    // The result of a lag depends on what came before, so its numeric model does not say what readers see.
    assert_eq!(run(false), ((2, 2), (1, 16)));
    assert_eq!(run(true), ((20, 20), (1, 20)));
}

#[test]
fn selective_and_always_ask_without_a_reader() {
    for (kind, n) in [("selective", 20), ("always", 20), ("auto", 0)] {
        let r = play(&barrier(kind, "lfoCHOP"), json!({"frames": 20, "outputs": false}));
        assert_eq!((cooks(&r, "n"), cooks(&r, "a"), cooks(&r, "z")), ((n, n), (n, n), (0, 0)), "{kind}");
    }
    let r = play(&barrier("always", "constantCHOP"), json!({"frames": 20}));
    assert_eq!((cooks(&r, "a"), cooks(&r, "n"), cooks(&r, "z")), ((1, 1), (20, 20), (20, 20)));
}

#[test]
fn flags_stop_and_forward() {
    let g = barrier("auto", "lfoCHOP");
    let flags = |f: u64, id: &str, k: &str, on: bool| json!({"frame": f, "flags": {"id": id, k: on}});
    let r = play(&g, json!({"frames": 30, "events": [flags(10, "m", "lock", true), flags(20, "m", "lock", false)]}));
    // Nothing asks the oscillator while its reader is locked.
    assert_eq!(at(&r, "a"), [(0, 9), (20, 29)]);
    assert_eq!(at(&r, "m"), [(0, 9), (20, 29)]);
    let r = play(&g, json!({"frames": 10, "flags": {"m": {"bypass": true}}}));
    assert_eq!((cooks(&r, "a"), cooks(&r, "m"), cooks(&r, "n")), ((10, 10), (0, 0), (10, 10)));
    let r = play(&g, json!({"frames": 30, "events": [{"frame": 10, "cooking": false}, {"frame": 20, "cooking": true}]}));
    assert_eq!(at(&r, "z"), [(0, 9), (20, 29)]);
}

#[test]
fn flags_of_the_program_count_and_components_pass_them_on() {
    let on = |id: &str, k: &str, v: bool| {
        let mut g = barrier("auto", "lfoCHOP");
        g.nodes
            .iter_mut()
            .find(|n| n.id == id)
            .unwrap()
            .params
            .insert(format!("@flag.{k}"), tdl::graph::Driver::Constant { value: json!(v) });
        g
    };
    let r = play(&on("m", "bypass", true), json!({"frames": 10}));
    assert_eq!((cooks(&r, "a"), cooks(&r, "m"), cooks(&r, "n")), ((10, 10), (0, 0), (10, 10)));
    let r = play(&on("m", "lock", true), json!({"frames": 10}));
    assert_eq!((cooks(&r, "a"), cooks(&r, "m")), ((0, 0), (0, 0)));
    // A scenario may still say otherwise, and a flag that is off changes nothing.
    let r = play(&on("m", "lock", true), json!({"frames": 10, "flags": {"m": {}}}));
    assert_eq!(cooks(&r, "m"), (10, 10));
    assert_eq!(cooks(&play(&on("m", "bypass", false), json!({"frames": 10})), "m"), (10, 10));
    let inside = |flag: Value| {
        let rows = [
            ("c/@", "baseCOMP", &[][..], flag),
            ("c/@/a", "lfoCHOP", &[][..], json!({})),
            ("c/@/n", "nullCHOP", &["c/@/a"][..], json!({})),
        ];
        play(&net(&rows, &["c/@/n"]), json!({"frames": 10}))
    };
    assert_eq!(cooks(&inside(json!({})), "c/@/a"), (10, 10));
    assert_eq!(cooks(&inside(json!({"@flag.allowCooking": false})), "c/@/a"), (0, 0));
    assert_eq!(cooks(&inside(json!({"@flag.allowCooking": true})), "c/@/a"), (10, 10));
    // Bypass of a component holds for everything in it, also when the scenario says so or takes it away.
    let bypass = |own: Value, scene: Value| {
        let rows =
            [("c/@", "baseCOMP", &[][..], own), ("c/@/a", "lfoCHOP", &[][..], json!({})), ("c/@/n", "nullCHOP", &["c/@/a"][..], json!({}))];
        cooks(&play(&net(&rows, &["c/@/n"]), json!({"frames": 10, "flags": scene})), "c/@/n")
    };
    let on = json!({"@flag.bypass": true});
    assert_eq!(
        (bypass(on.clone(), json!({})), bypass(on, json!({"c/@": {}})), bypass(json!({}), json!({"c/@": {"bypass": true}}))),
        ((0, 0), (10, 10), (0, 0))
    );
}

#[test]
fn output_operators_ask_for_themselves() {
    let g = net(
        &[
            ("a", "constantCHOP", &[], json!({})),
            ("on", "oscoutCHOP", &["a"], json!({"cookalways": true})),
            ("off", "oscoutCHOP", &["a"], json!({"cookalways": false})),
            ("movie", "moviefileoutTOP", &["i"], json!({})),
            ("i", "constantTOP", &[], json!({})),
        ],
        &[],
    );
    let r = play(&g, json!({"frames": 20}));
    let want = [("a", (1, 1)), ("i", (1, 1)), ("movie", (20, 20)), ("off", (0, 0)), ("on", (20, 20))];
    assert_eq!(all(&r), want.map(|(k, v)| (k.to_string(), v)).into());
}

#[test]
fn a_passive_observer_does_not_ask() {
    let g = |passive: Value| {
        net(&[("t", "lfoCHOP", &[], json!({})), ("i", "infoCHOP", &[], json!({"op": to("t"), "passive": passive}))], &["i"])
    };
    assert_eq!(cooks(&play(&g(json!(true)), json!({"frames": 9})), "t"), (0, 0));
    assert_eq!(cooks(&play(&g(json!(false)), json!({"frames": 9})), "t"), (9, 9));
}

// ---- time and state

#[test]
fn feedback_reads_the_previous_frame() {
    let g = net(
        &[
            ("i", "constantTOP", &[], json!({})),
            ("f", "feedbackTOP", &["i"], json!({"top": to("mix")})),
            ("mix", "crossTOP", &["i", "f"], json!({"cross": 0.9})),
        ],
        &["mix"],
    );
    let r = play(&g, json!({"frames": 10}));
    // Every cook of the loop is a reason for the next frame, although nothing outside changes.
    assert_eq!((cooks(&r, "i"), cooks(&r, "f"), cooks(&r, "mix")), ((1, 1), (10, 10), (10, 10)));
    assert_eq!(track(&r, "f").reasons()[&Reason::Delayed], 9);
    assert!(r.network.cycles.is_empty());
    let r = play(&g, json!({"frames": 10, "outputs": false}));
    assert_eq!(r.total().max, 0);
}

#[test]
fn a_feedback_chop_does_not_cook_its_input() {
    let g = |reset: bool| net(&[("t", "lfoCHOP", &[], json!({})), ("f", "feedbackCHOP", &["t"], json!({"reset": reset}))], &["f"]);
    assert_eq!(cooks(&play(&g(false), json!({"frames": 9})), "t"), (0, 0));
    assert_eq!(cooks(&play(&g(true), json!({"frames": 9})), "t"), (9, 9));
}

#[test]
fn a_cycle_within_a_frame_ends_and_stays_open() {
    let g = net(
        &[
            ("a", "mathCHOP", &["b"], json!({})),
            ("b", "mathCHOP", &["a"], json!({})),
            ("self", "mathCHOP", &["self"], json!({})),
            ("z", "nullCHOP", &["b", "self"], json!({})),
        ],
        &["z"],
    );
    let r = play(&g, json!({"frames": 10}));
    assert_eq!(r.network.cycles.len(), 2);
    for id in ["a", "b", "self", "z"] {
        let (min, max) = cooks(&r, id);
        assert!(min <= 1 && max == 10, "{id}: {min}..{max}");
    }
}

#[test]
fn time_slices_follow_the_timeline() {
    let g = net(
        &[("a", "constantCHOP", &[], json!({})), ("l", "lagCHOP", &["a"], json!({"lag1": 0.2})), ("d", "mouseinCHOP", &[], json!({}))],
        &["l", "d"],
    );
    let e = json!([{"frame": 10, "play": false}, {"frame": 20, "play": true}, {"frame": 25, "skip": 4}, {"frame": 26, "skip": 600}]);
    let r = play(&g, json!({"frames": 30, "events": e}));
    assert_eq!(at(&r, "a"), [(0, 0)]);
    assert_eq!(at(&r, "l"), [(0, 9), (20, 29)]);
    // A device does not wait for the timeline.
    assert_eq!(at(&r, "d"), [(0, 29)]);
    // 18 single frames, one slice of 5 frames and one that is cut to 200 ms.
    assert_eq!(track(&r, "l").samples, 18.0 + 5.0 + 12.0);
    let off = play(&g, json!({"frames": 30, "assume": {"lagCHOP.timeslice": false}}));
    assert_eq!(cooks(&off, "l"), (1, 1));
}

#[test]
fn two_operators_with_state_are_never_duplicates() {
    let twin = |class: &str| {
        let g = net(
            &[
                ("t", "lfoCHOP", &[], json!({})),
                ("x", class, &["t"], json!({})),
                ("y", class, &["t"], json!({})),
                ("z", "mathCHOP", &["x", "y"], json!({})),
            ],
            &["z"],
        );
        let r = play(&g, json!({}));
        analyze::candidates(&r, &g).iter().filter(|c| c.kind == "duplicate").count()
    };
    assert_eq!((twin("mathCHOP"), twin("lagCHOP"), twin("scriptCHOP")), (1, 0, 0));
}

#[test]
fn settled_inputs_and_unread_requests_are_reported() {
    let g = net(
        &[
            ("a", "constantCHOP", &[], json!({})),
            ("l", "lagCHOP", &["a"], json!({})),
            ("n", "nullCHOP", &["l"], json!({"cooktype": "selective"})),
        ],
        &[],
    );
    let r = play(&g, json!({}));
    let kinds: Vec<_> = analyze::candidates(&r, &g).iter().map(|c| (c.kind, c.operators.join(","))).collect();
    assert_eq!(kinds, [("settled_input", "l".to_string()), ("unread", "n".to_string())]);
}

// ---- uncertainty

#[test]
fn unknown_behavior_is_a_range_and_is_named() {
    let g = net(
        &[("s", "scriptCHOP", &[], json!({})), ("m", "mathCHOP", &["s"], json!({})), ("k", "constantCHOP", &[], json!({}))],
        &["m", "k"],
    );
    let r = play(&g, json!({"frames": 50}));
    assert_eq!((cooks(&r, "s"), cooks(&r, "m"), cooks(&r, "k")), ((1, 50), (1, 50), (1, 1)));
    let v = analyze::report(&r, None, contracts(), &g);
    assert_eq!(v["unknown"], json!([{"id": "s", "class": "scriptCHOP", "open": ["time"]}]));
    assert!(v["assumptions"].to_string().contains("the code in s"));
}

#[test]
fn a_driven_switch_of_the_behavior_leaves_it_open() {
    let g = net(&[("a", "constantCHOP", &[], json!({})), ("l", "lagCHOP", &["a"], json!({"timeslice": channel("a")}))], &["l"]);
    let r = play(&g, json!({"frames": 50}));
    assert_eq!(cooks(&r, "l"), (1, 50));
    assert_eq!(r.network.ops[1].unknown, ["time"]);
}

#[test]
fn what_lies_outside_stays_open() {
    let g = net(&[("m", "mathCHOP", &["external:mic"], json!({}))], &["m"]);
    let r = play(&g, json!({"frames": 50}));
    assert_eq!(cooks(&r, "m"), (1, 50));
    assert_eq!((r.inside().count(), r.total().max), (1, 50));
    let free = json!({"mode": "expression", "expr": "absTime.frame", "reads": [], "source": "asset:x"});
    let g = net(&[("m", "constantCHOP", &[], json!({"const0value": free}))], &["m"]);
    assert_eq!(cooks(&play(&g, json!({"frames": 50})), "m"), (1, 50));
}

#[test]
fn data_from_the_component_around_is_open_until_somebody_says_it() {
    let g = net(&[("in", "inCHOP", &[], json!({})), ("m", "mathCHOP", &["in"], json!({}))], &["m"]);
    let r = play(&g, json!({"frames": 50}));
    assert_eq!(cooks(&r, "m"), (1, 50));
    assert!(analyze::report(&r, None, contracts(), &g)["assumptions"].to_string().contains("arrives at in every frame"));
    assert_eq!(cooks(&play(&g, json!({"frames": 50, "inputs": {"in": "live"}})), "m"), (50, 50));
    let once = json!({"frames": 50, "inputs": {"in": "still"}, "events": [{"frame": 7, "touch": "in"}]});
    assert_eq!(at(&play(&g, once), "m"), [(0, 0), (7, 7)]);
}

#[test]
fn a_name_in_a_text_may_be_a_dependency() {
    let g = |text: &str| net(&[("osc", "lfoCHOP", &[], json!({})), ("s", "selectCHOP", &[], json!({"chops": text}))], &["s"]);
    for text in ["osc", "../sandbox/osc", "other osc"] {
        let r = play(&g(text), json!({"frames": 20}));
        assert_eq!((cooks(&r, "osc"), cooks(&r, "s")), ((0, 20), (1, 20)), "{text}");
    }
    assert_eq!(cooks(&play(&g("oscillator"), json!({"frames": 20})), "osc"), (0, 0));
}

#[test]
fn processor_boundaries_name_the_wait() {
    let g = |kind: Value| {
        net(
            &[
                ("n", "noiseTOP", &[], json!({})),
                ("c", "toptoCHOP", &[], json!({"top": to("n"), "downloadtype": kind})),
                ("p", "choptoPOP", &[], json!({"chop": to("c")})),
            ],
            &["p"],
        )
    };
    let look = |kind: &str| {
        let g = g(json!(kind));
        let v = analyze::report(&play(&g, json!({})), None, contracts(), &g);
        v["processor_boundaries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["direction"].to_string(), b["wait"].to_string()))
            .collect::<Vec<_>>()
    };
    let slow = look("immediate");
    assert_eq!((slow.len(), slow[0].0.as_str(), slow[1].0.as_str()), (2, "\"gpu_to_cpu\"", "\"cpu_to_gpu\""));
    assert!(slow[0].1.contains("waits") && look("nextframe")[0].1.contains("one frame old"));
}

#[test]
fn explanations_name_the_path_and_the_reason() {
    let g = switch(json!(0));
    let r = play(&g, json!({"frames": 20}));
    let why = |id: &str| analyze::explain(&r, id, contracts(), &g).unwrap()["why"].to_string();
    assert!(why("p").contains("p <- s <- n, which is displayed"), "{}", why("p"));
    assert!(why("q").contains("Nothing asks for it"), "{}", why("q"));
    assert!(analyze::explain(&r, "zz", contracts(), &g).is_none());
    let v = analyze::explain(&r, "p", contracts(), &g).unwrap();
    assert_eq!(v["facts"]["time"]["level"], "documented");
    assert!(v["facts"]["time"]["evidence"][0]["quote"].is_string());
}

#[test]
fn a_scenario_with_a_mistake_is_refused() {
    for bad in [
        json!({"frames": 0}),
        json!({"fps": 0.0}),
        json!({"frams": 3}),
        json!({"frames": 5, "events": [{"frame": 5, "touch": "a"}]}),
        json!({"events": [{"frame": 1, "dance": "a"}]}),
    ] {
        assert_eq!(code(Scenario::parse(&bad.to_string())), "E801", "{bad}");
    }
    let s = scene(json!({"viewers": ["nobody"]}));
    assert_eq!(code(run(&chain(), target(), contracts(), &s, Level::Inferred)), "E801");
}

// ---- optimization levels

#[test]
fn both_levels_agree_about_authored_operators() {
    let text = read("examples/offline/meters.tdl");
    let build = |level| {
        let libs = BTreeMap::new();
        let assets: BTreeMap<String, String> = BTreeMap::new();
        let job = tdl::compiler::Job {
            file: "meters.tdl",
            text: &text,
            sources: &libs,
            patch: "meters",
            target: target(),
            budget: Default::default(),
            strict: false,
        };
        let policy = tdl::lower::Policy { level: tdl::lower::Level::Open, rules: vec![], assets: &assets };
        ok(job.native_with(&policy, ROOT, &tdl::optimizer::Options { level, ..Default::default() })).graph
    };
    let (a, b) = (build(tdl::optimizer::OptLevel::O0), build(tdl::optimizer::OptLevel::O1));
    let inputs: BTreeMap<&String, &str> = a.nodes.iter().filter(|n| n.class == "inCHOP").map(|n| (&n.id, "live")).collect();
    assert_eq!(inputs.len(), 2);
    let (x, y) = (play(&a, json!({"inputs": inputs})), play(&b, json!({"inputs": inputs})));
    assert_eq!(x.total().min, x.total().max);
    assert!(y.total().max < x.total().max);
    let (p, q) = (all(&x), all(&y));
    for (id, c) in &q {
        if !b.generated.contains(id) {
            assert_eq!(Some(c), p.get(id), "{id}");
        }
    }
    let v = analyze::compare(("O0", &x), ("O1", &y));
    assert_eq!(v["O0"]["cooks"]["max"], x.total().max);
    assert_eq!(v["only_in_O1"], json!({}));
}

// ---- generated networks

/// The documented rule, taken literally: a request first asks all inputs, then the operator cooks if one of them
/// cooked or if it has another reason. Works only where every fact is known.
struct Literal<'a> {
    g: &'a Graph,
    dirty: BTreeMap<&'a str, bool>,
    done: BTreeMap<&'a str, bool>,
}

impl<'a> Literal<'a> {
    fn reads(&self, id: &str) -> Vec<&'a str> {
        let x = self.g.node(id).expect("node");
        let mut v: Vec<&str> = x.inputs.iter().flatten().map(|w| w.src.as_str()).collect();
        if x.class == "switchCHOP" {
            let tdl::graph::Driver::Constant { value } = &x.params["index"] else { panic!("known index") };
            v = vec![v[value.as_u64().unwrap() as usize]];
        }
        v.extend(x.params.values().flat_map(|d| d.sources()));
        v
    }

    fn request(&mut self, id: &'a str) -> bool {
        if let Some(c) = self.done.get(id) {
            return *c;
        }
        let mut cook = self.dirty[id];
        for r in self.reads(id) {
            cook |= self.request(r);
        }
        self.dirty.insert(id, false);
        self.done.insert(id, cook);
        cook
    }

    fn frame(&mut self, roots: &[&'a str], touched: Option<&'a str>) -> Vec<&'a str> {
        self.done.clear();
        for x in &self.g.nodes {
            if matches!(x.class.as_str(), "lfoCHOP" | "lagCHOP") || touched == Some(x.id.as_str()) {
                self.dirty.insert(&x.id, true);
            }
        }
        for r in roots {
            self.request(r);
        }
        // An operator that nothing asked still learns that its input is new.
        for x in &self.g.nodes {
            if !self.done.contains_key(x.id.as_str()) && self.reads(&x.id).iter().any(|r| self.done.get(r) == Some(&true)) {
                self.dirty.insert(&x.id, true);
            }
        }
        self.done.iter().filter(|(_, c)| **c).map(|(k, _)| *k).collect()
    }
}

type Rows = Vec<(u8, Vec<prop::sample::Index>, prop::sample::Index)>;

/// Operators read only earlier ones. `open` also makes operators whose behavior is not known.
fn random(rows: &Rows, open: bool) -> Graph {
    let ids: Vec<String> = (0..rows.len()).map(|i| format!("n{i:02}")).collect();
    let made: Vec<(&str, &str, Vec<&str>, Value)> = rows
        .iter()
        .enumerate()
        .map(|(i, (kind, reads, extra))| {
            let from = |k: usize| ids[reads[k % reads.len()].index(i)].as_str();
            let id = ids[i].as_str();
            if i == 0 {
                return (id, "constantCHOP", vec![], json!({}));
            }
            match kind % if open { 9 } else { 7 } {
                0 => (id, "constantCHOP", vec![], json!({})),
                1 => (id, "lfoCHOP", vec![], json!({})),
                2 => (id, "lagCHOP", vec![from(0)], json!({})),
                3 => (id, "switchCHOP", vec![from(0), from(1)], json!({"index": extra.index(2)})),
                4 => (id, "constantCHOP", vec![], json!({"const0value": channel(from(0))})),
                5 | 6 => (id, "mathCHOP", vec![from(0), from(1), from(2)], json!({})),
                7 => (id, "scriptCHOP", vec![from(0)], json!({})),
                _ => (id, "blendCHOP", vec![from(0), from(1)], json!({})),
            }
        })
        .collect();
    let rows: Vec<(&str, &str, &[&str], Value)> = made.iter().map(|(a, b, c, d)| (*a, *b, &c[..], d.clone())).collect();
    net(&rows, &[])
}

fn rows() -> impl Strategy<Value = Rows> {
    let row = (any::<u8>(), prop::collection::vec(any::<prop::sample::Index>(), 3), any::<prop::sample::Index>());
    prop::collection::vec(row, 1..24)
}

fn check<S: Strategy>(cases: u32, s: S, f: impl Fn(S::Value) -> Result<(), TestCaseError>) {
    let rng_seed = proptest::test_runner::RngSeed::Fixed(33550);
    let config = ProptestConfig { cases, failure_persistence: None, rng_seed, ..Default::default() };
    if let Err(e) = proptest::test_runner::TestRunner::new(config).run(&s, f) {
        panic!("{e}");
    }
}

#[test]
fn known_networks_cook_as_the_help_words_it() {
    let input = (rows(), prop::collection::vec(any::<prop::sample::Index>(), 1..4), any::<prop::sample::Index>(), 0u64..12);
    check(500, input, |(rows, roots, touched, frame)| {
        let g = random(&rows, false);
        let id = |i: &prop::sample::Index| g.nodes[i.index(g.nodes.len())].id.clone();
        let roots: Vec<String> = roots.iter().map(id).collect();
        let touched = id(&touched);
        let r = play(&g, json!({"frames": 12, "roots": roots, "events": [{"frame": frame, "touch": touched}]}));
        let mut m = Literal { g: &g, dirty: g.nodes.iter().map(|x| (x.id.as_str(), true)).collect(), done: BTreeMap::new() };
        let asked: Vec<&str> = roots.iter().map(String::as_str).collect();
        for f in 0..12 {
            let want = m.frame(&asked, (f == frame).then_some(touched.as_str()));
            for (_, o, t) in r.inside() {
                let got = t.trace.iter().find(|s| s.first <= f && f <= s.last).map_or(Tri::No, |s| s.cook);
                let wanted = if want.contains(&o.id.as_str()) { Tri::Yes } else { Tri::No };
                prop_assert!(got == wanted || got == Tri::Maybe, "{} in frame {f}: {got:?}, {wanted:?}", o.id);
            }
        }
        // The help leaves open whether an input that was not selected is news when something else makes it cook.
        let open = g.nodes.iter().any(|x| x.class == "switchCHOP");
        prop_assert!(open || r.inside().all(|(_, _, t)| t.cooks.min == t.cooks.max));
        Ok(())
    });
}

#[test]
fn ranges_hold_however_the_open_facts_turn_out() {
    let input = (rows(), any::<prop::sample::Index>(), any::<bool>(), any::<bool>());
    check(400, input, |(rows, root, ticks, wide)| {
        let g = random(&rows, true);
        let root = &g.nodes[root.index(g.nodes.len())].id;
        let s = json!({"frames": 9, "roots": [root], "events": [{"frame": 4, "touch": "n00"}]});
        let open = play(&g, s.clone());
        // The same network with one of the ways in which the two unknown classes can behave.
        let mut c = contracts().clone();
        let known = c.classes["constantCHOP"].time.clone().unwrap();
        let mut time = known.clone();
        time.is = Some(if ticks { Time::Always } else { Time::Never });
        c.classes.get_mut("scriptCHOP").unwrap().time = Some(time);
        let mut inputs = c.default.inputs.clone().unwrap();
        inputs.is = Some(if wide { Inputs::Rule(InputRule::All) } else { Inputs::Index { index: "nothing".into(), blend: false } });
        c.classes.get_mut("blendCHOP").unwrap().inputs = Some(inputs);
        c.classes
            .get_mut("blendCHOP")
            .unwrap()
            .defaults
            .insert("nothing".into(), serde_json::from_value(json!({"value": 1, "level": "inferred", "evidence": ["family"]})).unwrap());
        let one = ok(run(&g, target(), &c, &scene(s), Level::Inferred));
        for ((_, o, a), (_, _, b)) in open.inside().zip(one.inside()) {
            prop_assert!(a.cooks.min <= b.cooks.min && b.cooks.max <= a.cooks.max, "{}: {:?} {:?}", o.id, a.cooks, b.cooks);
            prop_assert!(b.cooks.min <= b.cooks.max && a.cooks.max <= 9);
        }
        Ok(())
    });
}

#[test]
fn equal_runs_and_reordered_rows_give_equal_counts() {
    check(100, rows(), |rows| {
        let mut g = random(&rows, true);
        let s = json!({"frames": 6, "roots": [g.nodes.last().unwrap().id]});
        let (a, b) = (play(&g, s.clone()), play(&g, s.clone()));
        prop_assert_eq!(analyze::report(&a, None, contracts(), &g).to_string(), analyze::report(&b, None, contracts(), &g).to_string());
        g.nodes.reverse();
        prop_assert_eq!(all(&a), all(&play(&g, s)));
        Ok(())
    });
}

#[test]
fn a_long_chain_needs_no_deep_stack() {
    let ids: Vec<String> = (0..20_000).map(|i| format!("n{i:05}")).collect();
    let mut rows: Vec<(&str, &str, Vec<&str>, Value)> = vec![(&ids[0], "lfoCHOP", vec![], json!({}))];
    rows.extend(ids.windows(2).map(|w| (w[1].as_str(), "mathCHOP", vec![w[0].as_str()], json!({}))));
    rows.reverse();
    let rows: Vec<(&str, &str, &[&str], Value)> = rows.iter().map(|(a, b, c, d)| (*a, *b, &c[..], d.clone())).collect();
    let last = ids.last().unwrap().as_str();
    let r = play(&net(&rows, &[last]), json!({"frames": 5}));
    assert_eq!(r.total(), Range { min: 100_000, max: 100_000 });
}

// ---- fixtures for a later comparison with a real build

fn cases() -> Vec<(&'static str, Graph, Value)> {
    let loop_ = net(
        &[
            ("i", "constantTOP", &[], json!({})),
            ("f", "feedbackTOP", &["i"], json!({"top": to("mix")})),
            ("mix", "crossTOP", &["i", "f"], json!({"cross": 0.9})),
        ],
        &["mix"],
    );
    let lag = net(&[("a", "constantCHOP", &[], json!({})), ("l", "lagCHOP", &["a"], json!({"lag1": 0.2}))], &["l"]);
    let script = net(&[("s", "scriptCHOP", &[], json!({})), ("m", "mathCHOP", &["s"], json!({}))], &["m"]);
    let set = |f: u64, id: &str, p: &str, v: Value| json!({"frame": f, "set": {"id": id, "param": p, "value": v}});
    let play_events = json!([{"frame": 10, "play": false}, {"frame": 20, "play": true}]);
    let news =
        json!([set(5, "a", "const0value", json!(2.0)), set(10, "a", "const0value", json!(3.0)), set(15, "a", "const0value", json!(0.5))]);
    let locked = json!([{"frame": 10, "flags": {"id": "m", "lock": true}}, {"frame": 20, "flags": {"id": "m", "lock": false}}]);
    vec![
        ("static_chain", chain(), json!({"frames": 30, "events": [set(10, "b", "gain", json!(3.0))]})),
        (
            "dirty_without_request",
            chain(),
            json!({"frames": 20, "events": [{"frame": 5, "touch": "side"}, {"frame": 9, "request": "side"}]}),
        ),
        ("nothing_displayed", chain(), json!({"frames": 10, "outputs": false})),
        ("switch_changes", switch(json!(0)), json!({"frames": 20, "events": [set(10, "s", "index", json!(1))]})),
        ("switch_driven", switch(channel("i")), json!({"frames": 20})),
        ("null_selective", barrier("selective", "constantCHOP"), json!({"frames": 20, "events": news})),
        ("null_selective_unread", barrier("selective", "lfoCHOP"), json!({"frames": 20, "outputs": false})),
        ("null_always", barrier("always", "constantCHOP"), json!({"frames": 20})),
        ("feedback_loop", loop_, json!({"frames": 20})),
        ("time_slice_pause", lag, json!({"frames": 30, "events": play_events})),
        ("lock", barrier("auto", "lfoCHOP"), json!({"frames": 30, "events": locked})),
        ("bypass", barrier("auto", "lfoCHOP"), json!({"frames": 10, "flags": {"m": {"bypass": true}}})),
        ("unknown_script", script, json!({"frames": 20})),
    ]
}

/// `TDL_BLESS=1 cargo test --test suite cook::fixtures` writes them again after a deliberate change of the contracts.
#[test]
fn fixtures_hold_the_current_prediction() {
    for (name, g, s) in cases() {
        let r = play(&g, s);
        let now = serde_json::to_string_pretty(&r.fixture(name, contracts(), &g)).unwrap() + "\n";
        let path = format!("tests/fixtures/cook/{name}.json");
        if std::env::var_os("TDL_BLESS").is_some() {
            std::fs::write(root().join(&path), &now).unwrap();
        }
        assert_eq!(read(&path), now, "{name}");
        // A fixture is complete: graph and scenario in it give the same prediction.
        let v: Value = serde_json::from_str(&now).unwrap();
        let again = play(&serde_json::from_value(v["graph"].clone()).unwrap(), v["scenario"].clone());
        assert_eq!(all(&again), all(&r), "{name}");
    }
}
