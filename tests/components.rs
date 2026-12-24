//! Components: a part of the program that stands in a network of its own.
mod common;
use common::*;
use std::collections::BTreeMap;
use tdl::graph::{Driver, Graph, container, relative, resolve};
use tdl::lower::Level;
use tdl::sync::Decisions;

const WALK: &str = r#"(module t)
(define-syntax follower
  (syntax-rules ()
    ((_ source k)
     (component
       (let [own (td/constantCHOP :id "own" :const0value (td-expr F32 :reads {:s (ref source)} :body (* k (channel :s 0))))
             sum (td/mathCHOP :id "sum" :inputs [own source] :chopop "add")]
         {:own own :sum sum})))))
(defpatch main []
  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        a (follower clock 2.0)
        b (follower (get a :sum) 3.0)
        out (td/mathCHOP :id "out" :inputs [(get a :sum) (get b :sum) clock] :chopop "add")]
    (outputs :v out)))"#;

fn build(text: &str) -> Graph {
    ok(native_with(text, Level::References, &[], BTreeMap::new())).graph
}

fn named<'g>(g: &'g Graph, name: &str) -> &'g tdl::graph::Node {
    g.nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", g.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()))
}

#[test]
fn a_component_holds_its_operators_and_wires_stay_inside() {
    let g = build(WALK);
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
    for n in ["clock", "a", "a/own", "a/sum", "b", "b/own", "b/sum", "out"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    assert_eq!(named(&g, "a").class, "baseCOMP");
    assert_eq!(named(&g, "a/own").id, "main/a/@/own");
    for n in &g.nodes {
        assert!(n.inputs.iter().flatten().all(|w| container(&w.src) == container(&n.id)), "{}", n.name);
    }
    // One connector per source, and code names operators from where it stands.
    assert_eq!(named(&g, "a/in_clock").class, "inCHOP");
    assert_eq!(named(&g, "a/out_sum").class, "outCHOP");
    let from = |n: &str| named(&g, n).inputs.iter().flatten().map(|w| (w.src.as_str(), w.out)).collect::<Vec<_>>();
    assert_eq!(from("a"), [("main/clock", 0)]);
    assert_eq!(from("b"), [("main/a/@", 0)]);
    assert_eq!(from("out"), [("main/a/@", 0), ("main/b/@", 0), ("main/clock", 0)]);
    let Driver::Expression { expr, reads, .. } = &named(&g, "b/own").params["const0value"] else { panic!("no expression") };
    assert!(expr.contains("op('in_a_sum')") && reads == &["main/b/@/in/a/sum"], "{expr} {reads:?}");
    // Without the borders every reader has its real source again.
    let d = g.direct();
    assert!(d.nodes.iter().all(|n| !n.name.contains("in_") && !n.name.contains("out_")));
    let out = d.nodes.iter().find(|n| n.name == "out").unwrap();
    assert_eq!(out.inputs.iter().flatten().map(|w| w.src.as_str()).collect::<Vec<_>>(), ["main/a/@/sum", "main/b/@/sum", "main/clock"]);
}

#[test]
fn wires_pass_every_border_on_their_way() {
    let g = build(
        r#"(module t)
(defpatch main []
  (let [s (td/constantCHOP :id "s")
        a (component (let [b (component (let [x (td/nullCHOP :id "x" :inputs [s])] x)) y (td/nullCHOP :id "y" :inputs [b])] {:x b :y y}))
        c (component (let [d (component (td/mathCHOP :id "z" :inputs [(get a :x) (get a :y) s]))] d))
        r (td/feedbackTOP :id "r" :top (ref (external "img" TOP)))]
    (outputs :v c :r r)))"#,
    );
    let from = |n: &str| named(&g, n).inputs.iter().flatten().map(|w| format!("{}:{}", w.src, w.out)).collect::<Vec<_>>();
    assert_eq!(from("a/b"), ["main/a/@/in/s:0"]);
    assert_eq!(from("c"), ["main/a/@:0", "main/a/@:1", "main/s:0"]);
    assert_eq!(named(&g, "c/d").inputs.len(), 3);
    assert_eq!(g.direct().nodes.iter().find(|n| n.name == "c/d/z").unwrap().inputs[0].as_ref().unwrap().src, "main/a/@/b/@/x");
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn programs_without_components_do_not_change() {
    let flat = WALK.replace("(component\n", "(clone \"x\"\n");
    let g = build(&flat);
    assert!(g.nodes.iter().all(|n| !n.name.contains('/') && !n.name.contains("in_clock") && n.class != "baseCOMP"));
}

#[test]
fn names_are_relative_to_the_component() {
    for (from, to, text) in [
        ("a", "b", "b"),
        ("a", "c/b", "c/b"),
        ("c/a", "b", "../b"),
        ("c/a", "c/b", "b"),
        ("c/a", "c", "../c"),
        ("c/d/a", "c/e/b", "../e/b"),
        ("c/a", "/project1/x", "/project1/x"),
    ] {
        assert_eq!(relative(from, to), text);
        assert_eq!(resolve(from, text), to);
    }
    assert_eq!(resolve("c/a", "../../x"), "../../x");
}

#[test]
fn a_component_is_made_first_and_removed_last() {
    let g = build(WALK);
    let mut w = World::new(&g);
    assert_eq!(w.live.objects.len(), g.nodes.len());
    let again = ok(w.sync(&g, &Decisions::new()));
    assert!(again.operations.is_empty(), "{:?}", again.operations);
    let small = build(&WALK.replace("b (follower (get a :sum) 3.0)\n", "").replace("(get b :sum) ", ""));
    let p = ok(w.sync(&small, &Decisions::new()));
    let gone: Vec<&str> = p
        .operations
        .iter()
        .filter_map(|o| if let tdl::plan::Operation::DeleteNode { name, .. } = o { Some(name.as_str()) } else { None })
        .collect();
    let last = |n: &str| gone.iter().position(|x| *x == n).unwrap();
    assert!(last("b/own") < last("b") && last("b/sum") < last("b"), "{gone:?}");
    let p = ok(w.sync(&g, &Decisions::new()));
    let made: Vec<&str> = p
        .operations
        .iter()
        .filter_map(|o| if let tdl::plan::Operation::CreateNode { name, .. } = o { Some(name.as_str()) } else { None })
        .collect();
    let at = |n: &str| made.iter().position(|x| *x == n).unwrap();
    assert!(at("b") < at("b/own") && at("b") < at("b/sum"), "{made:?}");
}

#[test]
fn a_component_with_work_of_a_person_is_not_removed() {
    let g = build(WALK);
    let mut w = World::new(&g);
    w.live.objects.push(tdl::snapshot::Object {
        name: "b/mine".into(),
        class: "nullCHOP".into(),
        handle: Some("u1".into()),
        ..Default::default()
    });
    let small = build(&WALK.replace("b (follower (get a :sum) 3.0)\n", "").replace("(get b :sum) ", ""));
    assert_eq!(code(w.sync(&small, &Decisions::new())), "E731");
}

#[test]
fn equal_computations_in_two_components_stay_apart() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)]]\n (let [a (component (let [v (* x 2.0) w (+ v x)] w)) b (component (let [v (* x 2.0) w (+ v x)] w))]\n (outputs :a a :b b)))";
    let n = ok(native_with(text, Level::References, &[], BTreeMap::new()));
    for c in ["a", "b"] {
        assert!(n.graph.nodes.iter().any(|x| x.name.starts_with(&format!("{c}/"))), "{c}");
    }
}

#[test]
fn a_component_needs_a_name() {
    let r = native_with("(module t)\n(defpatch main []\n (component (outputs :v 0.0)))", Level::References, &[], BTreeMap::new());
    assert!(["E103", "E210"].contains(&code(r).as_str()));
}
