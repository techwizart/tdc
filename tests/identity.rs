//! Three things that a program can say apart: the identity of an operator, its name in TouchDesigner and what the program itself calls it. And what
//! follows for operators that people put into a network.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::graph::Graph;
use tdl::lower::Level;
use tdl::plan::Operation;
use tdl::snapshot::{Object, Snapshot};

fn build(body: &str) -> Graph {
    ok(native_with(&format!("(module t)\n(defpatch main [] {body})"), Level::References, &[], BTreeMap::new())).graph
}

fn refused(body: &str) -> String {
    code(native_with(&format!("(module t)\n(defpatch main [] {body})"), Level::References, &[], BTreeMap::new()))
}

fn ids(g: &Graph) -> Vec<(&str, &str)> {
    g.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect()
}

#[test]
fn identity_name_and_binding_are_three_things() {
    let g = build(
        r#"(let [x (td/constantCHOP :id "/high/filter" :named "filter1") y (td/constantCHOP :id "/high/smooth") z (td/constantCHOP :named "loud")
                 box (component :id "deck" :named "left" (td/mathCHOP :id "m" :inputs [x] :gain (channel y 0)))]
             (outputs :x x :y y :z z :box box))"#,
    );
    let all = ids(&g);
    for one in [
        ("main/high/filter", "filter1"),
        ("main/high/smooth", "high_smooth"),
        ("main/z", "loud"),
        ("main/deck/@", "left"),
        ("main/deck/@/m", "left/m"),
    ] {
        assert!(all.contains(&one), "{one:?} in {all:?}");
    }
    // Nothing about the name is left among the parameters, and what names an operator uses the name that it gets.
    assert!(g.nodes.iter().all(|n| n.params.keys().all(|k| k != "@named")));
    let g = build(r#"(let [x (td/constantCHOP :named "src") y (td/constantCHOP :const0value (channel x 0))] (outputs :y y))"#);
    assert!(serde_json::to_string(&named(&g, "y").params).unwrap().contains("op('src')"));
    // A slash in the middle is a character like others, as it was before.
    assert_eq!(ids(&build(r#"(let [x (td/constantCHOP :id "a/b")] (outputs :x x))"#))[0].0, "main/a%2Fb");
}

#[test]
fn names_and_identities_that_cannot_be_are_refused() {
    for (what, code) in [
        (r#":named "two words""#, "E202"),
        (r#":named """#, "E202"),
        (r#":id "/a//b""#, "E202"),
        (r#":id "/@""#, "E202"),
        (r#":id "/""#, "E202"),
    ] {
        assert_eq!(refused(&format!("(let [x (td/constantCHOP {what})] (outputs :x x))")), code, "{what}");
    }
    let twice = r#"(let [x (td/constantCHOP :named "a") y (td/constantCHOP :named "a")] (outputs :x x :y y))"#;
    assert_eq!(refused(twice), "E202");
    assert_eq!(refused(r#"(let [x (td/constantCHOP :id "/a/b") y (td/constantCHOP :id "/a/b")] (outputs :x x :y y))"#), "E202");
}

#[test]
fn an_operator_of_somebody_else_in_a_component_is_read_where_it_stands() {
    let g = build(
        r#"(let [box (component :named "deck" (let [a (td/nullCHOP :id "a" :inputs [(external "deck/mine" CHOP)])
                                                    b (td/constantCHOP :id "b" :const0value (channel (external "deck/mine" CHOP) 0))] {:a a :b b}))
                 out (td/nullCHOP :id "out" :inputs [(get box :a)])]
             (outputs :out out))"#,
    );
    assert_eq!(named(&g, "deck/a").inputs[0].as_ref().unwrap().src, "external:deck/mine");
    assert!(!g.nodes.iter().any(|n| n.class == "inCHOP"), "{:?}", ids(&g));
}

/// The network after the first send, with an operator of a person between `a` and `out`.
fn between() -> (World, Graph) {
    let g = build(r#"(let [a (td/constantCHOP :id "a") out (td/nullCHOP :id "out" :inputs [a])] (outputs :out out))"#);
    let mut w = World::new(&g);
    ok(w.sync(&g, &Default::default()));
    w.live.objects.push(theirs("mine", "lagCHOP", vec![json!({"src": "a", "out": 0})]));
    w.object("main/out").inputs = vec![json!({"src": "mine", "out": 0})];
    (w, g)
}

fn theirs(name: &str, class: &str, inputs: Vec<Value>) -> Object {
    Object {
        name: name.into(),
        class: class.into(),
        handle: Some(format!("hand-{name}")),
        inputs,
        defaults_observed: true,
        consumers: Some(vec![]),
        ..Object::default()
    }
}

#[test]
fn an_operator_between_ours_does_not_stop_the_next_plans() {
    let (mut w, g) = between();
    for _ in 0..3 {
        let p = ok(w.sync(&g, &Default::default()));
        assert!(p.operations.is_empty(), "{:?}", p.operations);
    }
    assert_eq!(w.live.object("out").unwrap().inputs[0]["src"], "mine");
    // The graph says where the wire comes from, so what can flow there is checked as for every other wire.
    w.live.objects.iter_mut().find(|o| o.name == "mine").unwrap().class = "noiseTOP".into();
    let m = w.merge(&g, &Default::default());
    assert_eq!(m.conflicts.iter().map(|c| c.reason.as_str()).collect::<Vec<_>>(), ["invalid_result"]);
    assert!(m.conflicts[0].help().unwrap().contains("tdl sync release main/out"), "{:?}", m.conflicts[0].help());
}

#[test]
fn a_plan_takes_over_what_the_program_describes_and_nothing_else() {
    let g = build(
        r#"(let [a (td/constantCHOP :id "a" :const0value 2.0) box (component :id "rig" (td/nullCHOP :id "n" :inputs [a]))] (outputs :box box))"#,
    );
    let mut live = Snapshot::empty(&g.root, "p1", "s1", &g.build);
    let value = json!({"const0value": {"mode": "constant", "value": 2.0}});
    let mut a = theirs("a", "constantCHOP", vec![]);
    a.params = serde_json::from_value(value).unwrap();
    let wire = |n: &str| vec![json!({"src": n, "out": 0})];
    live.objects = vec![
        a,
        theirs("rig", "baseCOMP", wire("a")),
        theirs("rig/in1", "inCHOP", vec![]),
        theirs("rig/n", "nullCHOP", wire("rig/in1")),
        theirs("rig/out1", "outCHOP", wire("rig/n")),
        theirs("other", "noiseCHOP", vec![]),
    ];
    let plan = |live: &Snapshot| {
        let none = (Default::default(), Default::default(), Default::default());
        tdl::client::plan_change(&g, None, live, &Default::default(), &none.0, &none.1, &none.2, target())
    };
    assert_eq!(code(plan(&live)), "E731");
    live.adopting = vec!["*".into()];
    let p = ok(plan(&live)).change.unwrap().plan;
    let taken: Vec<(String, String)> = p.adopted();
    assert!(taken.contains(&("main/rig/@/in/a".into(), "rig/in1".into())), "{taken:?}");
    assert!(p.operations.iter().all(|o| matches!(o, Operation::AdoptNode { .. })), "{:?}", p.operations);
    assert_eq!(p.approvals_required.iter().map(String::as_str).collect::<Vec<_>>(), ["adopt:main/a", "adopt:main/rig/@"]);
    assert!(p.notes.iter().any(|n| n.starts_with("other stays")), "{:?}", p.notes);
    assert_eq!(p.base_revision, live.revision());
    // One that a Replicator made belongs to it.
    live.objects[0].opaque = json!({"replicator": "/project1/r"});
    let p = ok(plan(&live)).merged.unwrap();
    assert_eq!(p.conflicts.iter().map(|c| c.reason.as_str()).collect::<Vec<_>>(), ["name_taken"]);
}
