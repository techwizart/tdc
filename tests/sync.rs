//! Merge, planning and modeled application. Every host here is a model.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::lower::Level;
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
    let src = read("examples/cube.tdl");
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

#[test]
fn a_released_field_belongs_to_the_user() {
    let mut w = World::new(&math(2.0, ""));
    let released = graph(
        "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\" :const0value 0.5)\n  m (td/mathCHOP :id \"m\" :inputs [a])]\n (outputs :v m)))",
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

const GRADE: &str = "(module t)\n(extern grade :kind :glsl-pixel :operator :glslTOP :asset \"shaders/grade.frag\"\n :inputs [TOP] :outputs [TOP] :uniforms {:uGain F32} :alpha :preserve :color-space :linear :resolution :input0 :reason \"grade\")\n(defpatch main [[image TOP] [gain F32]]\n (outputs :image (grade image :id \"grade\" :uGain 1.5)))";

fn shader(text: &str) -> tdl::graph::Graph {
    let src = GRADE.replace(" [gain F32]", "");
    ok(native_with(&src, Level::Declared, &["shaders/grade.frag"], BTreeMap::from([("shaders/grade.frag".into(), text.to_string())]))).graph
}

#[test]
fn external_text_conflicts_and_unknown_consumers_block() {
    let text = read("examples/grade.frag");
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
