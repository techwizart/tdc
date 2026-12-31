//! Merge, planning and modeled application. Every host here is a model.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::sync::{Choice, Decisions};

fn math(gain: f64, extra: &str) -> tdl::graph::Graph {
    graph(&format!(
        "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\" :const0value 0.5)\n  m (td/mathCHOP :id \"m\" :inputs [a] :gain {gain:?}{extra})]\n (outputs :v m)))"
    ))
}

fn wired(x: &str, y: &str) -> tdl::graph::Graph {
    graph(&format!(
        "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\") b (td/constantCHOP :id \"b\") c (td/constantCHOP :id \"c\") d (td/constantCHOP :id \"d\")\n  m (td/mathCHOP :id \"m\" :inputs [{x} {y}])]\n (outputs :v m)))"
    ))
}

fn decide(at: &str, c: Choice) -> Decisions {
    BTreeMap::from([(at.to_string(), c)])
}

#[test]
fn cube_coefficient_changes_one_field() {
    let src = read("examples/offline/cube.tdl");
    let mut w = World::new(&graph(&src));
    let before = w.live.clone();
    let p = ok(w.sync(&graph(&src.replace("2.2", "2.4")), &Decisions::new()));
    assert_eq!(
        serde_json::to_value(&p.operations).unwrap(),
        json!([{"kind": "SetParam", "id": "main/h/mul", "expected_type": "mathCHOP", "field": "gain", "mode": "constant", "before": 2.2, "after": 2.4}])
    );
    assert!(p.state.is_empty() && p.approvals_required.is_empty());
    let same = |s: &tdl::snapshot::Snapshot| s.objects.iter().map(|o| (o.name.clone(), o.handle.clone())).collect::<Vec<_>>();
    assert_eq!(same(&before), same(&w.live));
}

#[test]
fn divergent_edit_conflicts_and_each_choice_works() {
    for (c, want, pins, left) in [(Choice::Source, 0.81, 0, 0), (Choice::Live, 0.6, 0, 1), (Choice::Pin, 0.6, 1, 1)] {
        let mut w = World::new(&math(0.72, ""));
        w.edit("main/m", "gain", 0.6);
        let next = math(0.81, "");
        let m = w.merge(&next, &Decisions::new());
        assert_eq!((m.conflicts.len(), m.conflicts[0].code.as_str()), (1, "E510"));
        assert_eq!(m.conflicts[0].address(), "main/m#par.gain");
        let base = w.base.clone();
        assert_eq!(code(w.sync(&next, &Decisions::new())), "E510");
        assert_eq!(w.base, base);
        ok(w.sync(&next, &decide("main/m#par.gain", c)));
        assert_eq!(w.value("main/m", "gain"), want);
        assert_eq!((w.base.overrides.pins(), w.base.overrides.count()), (pins, left));
    }
}

#[test]
fn restoring_a_value_restores_inheritance() {
    let g = math(0.72, "");
    let mut w = World::new(&g);
    w.edit("main/m", "gain", 0.3);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    assert_eq!(w.base.overrides.count(), 1);
    w.edit("main/m", "gain", 0.72);
    ok(w.sync(&g, &Decisions::new()));
    assert_eq!(w.base.overrides.count(), 0);
    ok(w.sync(&math(0.249, ""), &Decisions::new()));
    assert_eq!(w.value("main/m", "gain"), 0.249);
}

#[test]
fn a_pin_survives_program_changes() {
    let mut w = World::new(&math(0.72, ""));
    w.base.overrides.set("main/m", "par.gain", json!({"mode": "constant", "value": 0.72}), true);
    ok(w.sync(&math(0.249, ""), &Decisions::new()));
    assert_eq!((w.value("main/m", "gain"), w.base.overrides.pins()), (0.72, 1));
    w.edit("main/m", "gain", 0.5);
    let m = w.merge(&math(0.249, ""), &Decisions::new());
    assert_eq!(m.conflicts[0].reason, "pin_edited");
}

#[test]
fn source_change_under_an_override_is_visible() {
    let mut w = World::new(&math(0.72, ""));
    w.edit("main/m", "gain", 0.3);
    ok(w.sync(&math(0.72, ""), &Decisions::new()));
    assert_eq!(w.merge(&math(0.9, ""), &Decisions::new()).conflicts[0].reason, "source_masked");
    // The program adopts the manual value: the override disappears without a conflict.
    let p = ok(w.sync(&math(0.3, ""), &Decisions::new()));
    assert!(p.operations.is_empty());
    assert_eq!(w.base.overrides.count(), 0);
}

#[test]
fn independent_slots_merge_and_equal_slots_conflict() {
    let mut w = World::new(&wired("a", "b"));
    w.object("main/m").inputs[1] = json!({"src": "d", "out": 0});
    ok(w.sync(&wired("c", "b"), &Decisions::new()));
    let names: Vec<Value> = w.object("main/m").inputs.iter().map(|i| i["src"].clone()).collect();
    assert_eq!(names, [json!("c"), json!("d")]);
    let mut w = World::new(&wired("a", "b"));
    w.object("main/m").inputs[0] = json!({"src": "d", "out": 0});
    assert_eq!(w.merge(&wired("c", "b"), &Decisions::new()).conflicts[0].address(), "main/m#in.0");
    // Different slot counts are never merged by offset.
    let mut w = World::new(&wired("a", "b"));
    w.object("main/m").inputs.insert(0, json!({"src": "d", "out": 0}));
    assert_eq!(w.merge(&wired("c", "b"), &Decisions::new()).conflicts[0].address(), "main/m#inputs");
    ok(w.sync(&wired("a", "b"), &Decisions::new()));
    assert_eq!(w.object("main/m").inputs.len(), 3);
}

/// Another build told how many wires a Count CHOP takes. That does not prove what an empty input means here, so nobody merges by the numbers of its inputs.
#[test]
fn wires_merge_by_slot_only_where_this_build_told_the_slots() {
    let counted = |wires: &str| {
        graph(&format!(
            "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\") b (td/constantCHOP :id \"b\") c (td/constantCHOP :id \"c\")\n  m (td/countCHOP :id \"m\" :inputs [{wires}])]\n (outputs :a a :b b :c c :m m)))"
        ))
    };
    // The program takes the first wire away while a person adds one at the end.
    let mut w = World::new(&counted("a b"));
    w.object("main/m").inputs.push(json!({"src": "c", "out": 0}));
    let by = |t| ok(tdl::sync::merge(&w.base, &counted("b"), &w.live, &Decisions::new(), t));
    assert_eq!(by(target()).conflicts.iter().map(|c| c.address()).collect::<Vec<_>>(), ["main/m#inputs"]);
    assert!(by(measured()).conflicts.is_empty());
    let there = |w: &mut World| w.object("main/m").inputs.iter().map(|i| i["src"].clone()).collect::<Vec<_>>();
    assert_eq!(code(w.sync(&counted("b"), &Decisions::new())), "E510");
    assert_eq!(there(&mut w), [json!("a"), json!("b"), json!("c")]);
    // Without a change in the program, the wire of the person stays.
    ok(w.sync(&counted("a b"), &Decisions::new()));
    assert_eq!(there(&mut w), [json!("a"), json!("b"), json!("c")]);
    // Edits of different inputs of a list with the same length still go together.
    let mut w = World::new(&counted("a b"));
    w.object("main/m").inputs[1] = json!({"src": "c", "out": 0});
    ok(w.sync(&counted("b b"), &Decisions::new()));
    assert_eq!(there(&mut w), [json!("b"), json!("c")]);
}

/// What comes back without one of its sources gives no wire to another input, unless any number of them fits.
#[test]
fn an_operator_that_comes_back_keeps_the_places_of_its_wires() {
    for (class, want) in [("countCHOP", vec![Value::Null, json!("b")]), ("mathCHOP", vec![json!("b")])] {
        let g = graph(&format!(
            "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\") b (td/constantCHOP :id \"b\")\n  m (td/{class} :id \"m\" :inputs [a b])]\n (outputs :a a :b b :m m)))"
        ));
        let mut w = World::new(&g);
        w.live.objects.retain(|o| o.name != "a" && o.name != "m");
        ok(w.sync(&g, &decide("main/m", Choice::Source)));
        assert!(w.live.object("a").is_none());
        let there: Vec<Value> = w.object("main/m").inputs.iter().map(|i| i["src"].clone()).collect();
        assert_eq!(there, want, "{class}");
    }
}

#[test]
fn a_released_field_belongs_to_the_user() {
    let mut w = World::new(&math(2.0, ""));
    let released = graph(
        "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\" :const0value 0.5)\n  m (td/mathCHOP :id \"m\" :inputs [a] :gain (keep-observed))]\n (outputs :v m)))",
    );
    let m = w.merge(&released, &Decisions::new());
    assert!(m.notes.iter().any(|n| n.contains("par.gain is released")));
    assert!(ok(w.sync(&released, &Decisions::new())).operations.is_empty());
    assert_eq!(w.value("main/m", "gain"), 2.0);
    w.edit("main/m", "gain", 7.0);
    assert!(ok(w.sync(&released, &Decisions::new())).operations.is_empty());
    assert_eq!((w.value("main/m", "gain"), w.base.overrides.count()), (7.0, 0));
    // Taking control again over a field that the user changed since the last read-back is a conflict.
    w.edit("main/m", "gain", 8.0);
    assert_eq!(w.merge(&math(2.0, ""), &Decisions::new()).conflicts[0].code, "E510");
}

/// One operator `m` with these options, beside others that its parameters can name.
fn one(class: &str, options: &str) -> tdl::graph::Graph {
    one_at(OptLevel::O0, class, options)
}

fn one_at(level: OptLevel, class: &str, options: &str) -> tdl::graph::Graph {
    let inputs = if ["mathCHOP", "speedCHOP", "lagCHOP"].contains(&class) { ":inputs [a] " } else { "" };
    let src = format!(
        "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\") b (td/mathCHOP :id \"b\" :inputs [a] :gain 3.0) c (td/geometryCOMP :id \"c\") d (td/geometryCOMP :id \"d\")\n  m (td/{class} :id \"m\" {inputs}{options})]\n (outputs :v m :b b :c c :d d)))"
    );
    ok(native_at(&src, Level::Open, &Options { level, ..Default::default() })).graph
}

/// Parameters of `main/m` that a plan sets back, with the mode that they had.
fn resets(p: &tdl::plan::Plan) -> Vec<(String, String)> {
    let one = |o: &tdl::plan::Operation| match serde_json::to_value(o).unwrap() {
        v if v["kind"] == "SetParam" && v["mode"] == "default" => {
            assert_eq!((&v["id"], &v["after"]), (&json!("main/m"), &Value::Null));
            (v["field"].as_str().unwrap().to_string(), v["before_mode"].as_str().unwrap().to_string())
        }
        v => panic!("the plan does something else: {v}"),
    };
    p.operations.iter().map(one).collect()
}

#[test]
fn a_parameter_that_the_program_stops_setting_goes_back_to_its_default() {
    // Class, what the program said, the parameter, and the mode of its value.
    let cases = [
        ("mathCHOP", ":gain 2.0", "gain", "constant"),
        ("mathCHOP", ":chopop \"add\"", "chopop", "constant"),
        ("mathCHOP", ":gain (td-expr F32 :reads {:x (ref a)} :body (channel :x 0))", "gain", "expression"),
        ("mathCHOP", ":gain (opaque :expression \"absTime.seconds % 4\")", "gain", "expression"),
        ("mathCHOP", ":gain (bind (param (ref b) :gain))", "gain", "bind"),
        ("geometryCOMP", ":instanceop (ref a)", "instanceop", "reference"),
        ("renderTOP", ":geometry [(ref c) (ref d)]", "geometry", "references"),
        ("constantCHOP", ":const0value 2.0", "const0value", "constant"),
        ("constantCHOP", ":const1value 2.0", "const1value", "constant"),
    ];
    for (level, (class, said, param, mode)) in [OptLevel::O0, OptLevel::O1].into_iter().flat_map(|l| cases.map(|c| (l, c))) {
        let (with, without) = (one_at(level, class, said), one_at(level, class, ""));
        let mut w = World::new(&with);
        let p = ok(w.sync(&without, &Decisions::new()));
        assert_eq!(resets(&p), [(param.to_string(), mode.to_string())], "{said}");
        assert!(!w.object("main/m").params.contains_key(param), "{said}");
        // `sync` checked that the next plan is empty. From now on the parameter belongs to the person.
        w.edit("main/m", param, 7.0);
        assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty(), "{said}");
        assert_eq!((w.value("main/m", param), w.base.overrides.count()), (7.0, 0), "{said}");
    }
}

#[test]
fn code_that_only_follows_a_new_name_is_still_the_value_of_the_program() {
    let mut w = World::new(&one("mathCHOP", ":gain (td-expr F32 :reads {:x (ref a)} :body (channel :x 0))"));
    let code = w.object("main/m").params["gain"]["expr"].as_str().unwrap().replace("op('a')", "op('clock')");
    // Somebody gave `a` another name, and TouchDesigner wrote that into the expression.
    w.object("main/a").name = "clock".into();
    w.object("main/m").params.insert("gain".into(), json!({"mode": "expression", "expr": code}));
    for o in w.live.objects.iter_mut().flat_map(|o| &mut o.inputs).filter(|i| i["src"] == "a") {
        o["src"] = json!("clock");
    }
    assert_eq!(resets(&ok(w.sync(&one("mathCHOP", ""), &Decisions::new()))), [("gain".to_string(), "expression".to_string())]);
}

#[test]
fn a_reset_is_announced_with_the_value_that_goes() {
    let w = World::new(&one("mathCHOP", ":gain 2.0 :postoff 1.0"));
    let notes = w.merge(&one("mathCHOP", ":postoff 1.0"), &Decisions::new()).notes;
    assert_eq!(notes, ["main/m.gain goes back to its default, because the program does not set it any more; it was constant 2.0"]);
    // What the compiler uses of its own operators is no news.
    let w = World::new(&graph("(module t)\n(defpatch main [[x (Signal F32)]] (outputs :v (* x 2.0)))"));
    let notes = w.merge(&graph("(module t)\n(defpatch main [[x (Signal F32)]] (outputs :v (+ x 2.0)))"), &Decisions::new()).notes;
    assert!(!notes.iter().any(|n| n.contains("default")), "{notes:?}");
}

#[test]
fn what_a_person_did_is_not_reset_with_the_program() {
    let (with, without) = (one("mathCHOP", ":gain 2.0"), one("mathCHOP", ""));
    let constant = |v: f64| json!({"mode": "constant", "value": v});
    let kept = |w: &mut World, value: f64| {
        let m = w.merge(&without, &Decisions::new());
        assert!(m.notes.iter().any(|n| n.contains("par.gain is released")), "{:?}", m.notes);
        assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty());
        assert_eq!((w.value("main/m", "gain"), w.base.overrides.count()), (value, 0));
    };
    // Changed since the last read-back.
    let mut w = World::new(&with);
    w.edit("main/m", "gain", 5.0);
    kept(&mut w, 5.0);
    // Another driver with the same number is an edit as well.
    let mut w = World::new(&with);
    w.object("main/m").params.insert("gain".into(), json!({"mode": "expression", "expr": "2.0"}));
    assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty());
    assert_eq!(w.object("main/m").params["gain"]["expr"], "2.0");
    // Confirmed as an override earlier.
    let mut w = World::new(&with);
    w.edit("main/m", "gain", 5.0);
    ok(w.sync(&with, &Decisions::new()));
    assert_eq!(w.base.overrides.count(), 1);
    kept(&mut w, 5.0);
    // Pinned, also with the value of the program.
    let mut w = World::new(&with);
    w.base.overrides.set("main/m", "par.gain", constant(2.0), true);
    kept(&mut w, 2.0);
    // The override was given back, but its value still stands there: that is not what the program had set.
    let mut w = World::new(&with);
    w.edit("main/m", "gain", 5.0);
    ok(w.sync(&with, &Decisions::new()));
    assert!(w.base.overrides.release("main/m", "par.gain"));
    kept(&mut w, 5.0);
    // Back at the default by hand: nothing is left to do.
    let mut w = World::new(&with);
    w.object("main/m").params.remove("gain");
    assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty());
}

#[test]
fn values_that_the_program_never_set_stay() {
    // Never named, and named only to keep it: before, afterwards, and in a later block.
    for (first, then) in [("", ""), (":gain (keep-observed)", ""), ("", ":gain (keep-observed)"), (":gain 2.0", ":gain (keep-observed)")] {
        let mut w = World::new(&one("mathCHOP", first));
        w.edit("main/m", "gain", 2.0);
        w.edit("main/m", "postoff", 4.0);
        ok(w.sync(&one("mathCHOP", first), &Decisions::new()));
        assert!(ok(w.sync(&one("mathCHOP", then), &Decisions::new())).operations.is_empty(), "{first} -> {then}");
        assert_eq!((w.value("main/m", "gain"), w.value("main/m", "postoff")), (2.0, 4.0));
    }
    let mut w = World::new(&one("constantCHOP", ":const1value 2.0"));
    assert!(ok(w.sync(&one("constantCHOP", ":const1value (keep-observed)"), &Decisions::new())).operations.is_empty());
    // The base does not say that the program had set the value.
    let mut w = World::new(&one("mathCHOP", ":gain 2.0"));
    let without = one("mathCHOP", "");
    w.base = tdl::sync::Base::confirm(&without, &Default::default(), &w.live, target());
    assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty());
    assert_eq!(w.value("main/m", "gain"), 2.0);
    // A host that does not tell defaults cannot confirm one.
    let mut w = World::new(&one("mathCHOP", ":gain 2.0"));
    w.object("main/m").defaults_observed = false;
    w.base = tdl::sync::Base::confirm(&one("mathCHOP", ":gain 2.0"), &Default::default(), &w.live, target());
    assert!(ok(w.sync(&without, &Decisions::new())).operations.is_empty());
}

#[test]
fn flags_and_contents_that_the_program_stops_naming_stay() {
    let mut w = World::new(&one("constantCHOP", ":flags {:viewer true}"));
    assert!(ok(w.sync(&one("constantCHOP", ""), &Decisions::new())).operations.is_empty());
    let mut w = World::new(&one("textDAT", ":content \"a\""));
    assert!(ok(w.sync(&one("textDAT", ""), &Decisions::new())).operations.is_empty());
    assert_eq!(w.object("main/m").content.as_deref(), Some("a"));
}

#[test]
fn a_reset_asks_like_any_change_of_the_same_parameter() {
    for (class, first, second, less) in [
        ("speedCHOP", ":speed 2.0", ":speed 3.0", ""),
        ("lagCHOP", ":lag1 0.5", ":lag1 0.6", ""),
        ("mathCHOP", ":gain 2.0", ":gain 3.0", ""),
    ] {
        let w = World::new(&one(class, first));
        let plan = |g: &tdl::graph::Graph| {
            let m = w.merge(g, &Decisions::new());
            let none = Default::default();
            ok(tdl::plan::build(&tdl::plan::Request {
                graph: &m.graph,
                live: &w.live,
                target: target(),
                deletes: &m.deletes,
                approvals: &none,
            }))
        };
        let (change, reset) = (plan(&one(class, second)), plan(&one(class, less)));
        assert_eq!((change.operations.len(), reset.operations.len()), (1, 1), "{class}");
        assert_eq!((change.approvals_required, change.state), (reset.approvals_required, reset.state), "{class}");
    }
}

#[test]
fn deletion_needs_evidence() {
    let two = math(2.0, "");
    let one = graph("(module t)\n(defpatch main []\n (outputs :v (td/constantCHOP :id \"a\" :const0value 0.5)))");
    let mut w = World::new(&two);
    let p = ok(w.sync(&one, &Decisions::new()));
    assert_eq!(p.approvals_required.iter().collect::<Vec<_>>(), ["delete:main/m"]);
    assert_eq!(w.live.objects.len(), 1);
    let mut w = World::new(&two);
    w.edit("main/m", "postoff", 1.0);
    assert_eq!(w.merge(&one, &Decisions::new()).conflicts[0].reason, "delete_edit");
    let mut w = World::new(&two);
    w.object("main/m").consumers = None;
    assert_eq!(code(w.sync(&one, &Decisions::new())), "E731");
    // An operator of the user reads the node.
    let mut w = World::new(&two);
    let user = tdl::snapshot::Object {
        name: "mine".into(),
        class: "nullCHOP".into(),
        handle: Some("u1".into()),
        inputs: vec![json!({"src": "m", "out": 0})],
        ..Default::default()
    };
    w.live.objects.push(user.clone());
    assert_eq!(code(w.sync(&one, &Decisions::new())), "E731");
    // Unrelated user nodes stay untouched by every other operation.
    ok(w.sync(&math(3.0, ""), &Decisions::new()));
    assert_eq!(w.live.objects.last(), Some(&user));
}

#[test]
fn manual_deletion_becomes_a_tombstone_and_partial_snapshots_prove_nothing() {
    let g = wired("a", "b");
    let mut w = World::new(&g);
    w.live.objects.retain(|o| o.name != "d");
    ok(w.sync(&g, &Decisions::new()));
    assert!(w.base.overrides.tombstones.contains("main/d"));
    assert_eq!(w.live.objects.len(), 4);
    let mut w = World::new(&g);
    w.live.objects.retain(|o| o.name != "d");
    w.live.complete = false;
    assert_eq!(w.merge(&g, &Decisions::new()).conflicts[0].code, "E702");
    // Deleting an operator that a remaining wire needs cannot be accepted silently.
    let mut w = World::new(&g);
    w.live.objects.retain(|o| o.name != "a");
    w.object("main/m").inputs[0] = Value::Null;
    let m = w.merge(&g, &Decisions::new());
    assert!(m.conflicts.is_empty(), "both edits come from the same side: {:?}", m.conflicts);
    let mut w = World::new(&g);
    w.live.objects.retain(|o| o.name != "c");
    assert_eq!(w.merge(&wired("c", "b"), &Decisions::new()).conflicts[0].reason, "invalid_result");
}

#[test]
fn renames_keep_identity_and_substitutions_do_not() {
    let g = math(2.0, "");
    let mut w = World::new(&g);
    w.object("main/m").name = "renamed".into();
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    let p = ok(w.sync(&math(3.0, ""), &Decisions::new()));
    assert_eq!(p.operations.len(), 1);
    assert_eq!(w.object("main/m").name, "renamed");
    w.object("main/m").handle = Some("other".into());
    assert_eq!(w.merge(&g, &Decisions::new()).conflicts[0].code, "E712");
    // A copy that duplicated the stored label is not adopted.
    let mut w = World::new(&g);
    let mut copy = w.object("main/m").clone();
    copy.name = "m1".into();
    copy.handle = Some("copy".into());
    w.live.objects.push(copy);
    assert_eq!(code(tdl::sync::merge(&w.base, &g, &w.live, &Decisions::new(), target())), "E712");
}

#[test]
fn drivers_are_compared_by_mode_and_text() {
    let g = math(2.0, "");
    let mut w = World::new(&g);
    // The same number under another mode is a different driver.
    w.object("main/m").params.insert("gain".into(), json!({"mode": "expression", "expr": "2.0"}));
    let m = w.merge(&math(3.0, ""), &Decisions::new());
    assert_eq!(m.conflicts[0].reason, "divergent");
    ok(w.sync(&g, &Decisions::new()));
    w.object("main/m").evaluated.insert("gain".into(), json!(2.0));
    let r = w.live.revision();
    w.object("main/m").evaluated.insert("gain".into(), json!(9.0));
    assert_eq!(w.live.revision(), r);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    assert_eq!(w.object("main/m").params["gain"]["expr"], "2.0");
}

const GRADE: &str = "(module t)\n(defpatch main [[image TOP] [gain F32]]\n (outputs :image (td/glslTOP :id \"grade\" :inputs [image] :vec [{:name \"uGain\" :valuex 1.5}] :pixeldat (ref (td/textDAT :id \"/grade/code\" :content (asset \"shaders/grade.frag\"))))))";

fn shader(text: &str) -> tdl::graph::Graph {
    let src = GRADE.replace(" [gain F32]", "");
    ok(native_with(&src, Level::Declared, &["shaders/grade.frag"], BTreeMap::from([("shaders/grade.frag".into(), text.to_string())]))).graph
}

#[test]
fn external_text_conflicts_and_unknown_consumers_block() {
    let text = read("examples/fragments/grade.frag");
    let g = shader(&text);
    let mut w = World::new(&g);
    let dat = g.nodes.iter().find(|n| n.content.is_some()).unwrap().id.clone();
    let mine = shader(&text.replace("c.rgb", "c.bgr"));
    w.object(&dat).content = Some(text.replace("c.a", "1.0"));
    let m = w.merge(&mine, &Decisions::new());
    assert_eq!((m.conflicts[0].code.as_str(), m.conflicts[0].field.as_deref()), ("E510", Some("content")));
    let mut w = World::new(&g);
    w.object(&dat).consumers = None;
    assert_eq!(code(w.sync(&mine, &Decisions::new())), "E610");
    w.object(&dat).consumers = Some(vec![]);
    ok(w.sync(&mine, &Decisions::new()));
    assert!(w.object(&dat).content.as_ref().unwrap().contains("c.bgr"));
}

#[test]
fn state_changes_need_approval() {
    let src = |t: f64| {
        format!(
            "(module t)\n(defpatch main [[x (Signal F32)]]\n (let [e (lag x :key \"env\" :attack (seconds {t:?}) :release (seconds 0.3))] (outputs :e e)))"
        )
    };
    let w = World::new(&graph(&src(0.1)));
    let m = w.merge(&graph(&src(0.2)), &Decisions::new());
    let none = Default::default();
    let p = ok(tdl::plan::build(&tdl::plan::Request {
        graph: &m.graph,
        live: &w.live,
        target: target(),
        deletes: &m.deletes,
        approvals: &none,
    }));
    assert_eq!(p.operations.len(), 1);
    match p.state.get("main/env").map(String::as_str) {
        Some("keep") => assert!(p.approvals_required.is_empty()),
        Some("unknown") => assert_eq!(code(p.require_approvals()), "E730"),
        x => panic!("unexpected state impact {x:?}"),
    }
}
