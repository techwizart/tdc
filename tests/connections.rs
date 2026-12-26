//! Wires of every kind: second outputs, connectors of components that nobody described, long and sparse lists of inputs, loops that wait a frame,
//! and the wires between components from top to bottom.
mod common;
use common::*;
use std::collections::BTreeMap;
use tdl::graph::Graph;
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::snapshot::Snapshot;

fn at(body: &str, level: OptLevel) -> tdl::diag::Res<Graph> {
    let text = format!("(module t)\n(defpatch main []\n  {body})");
    native_at(&text, Level::Open, &Options { level, ..Options::default() }).map(|n| n.graph)
}

/// Sends a program to the model and imports it. Both levels of the optimizer make the same of both sources.
#[track_caller]
fn round(body: &str) -> (Graph, Snapshot, String) {
    let g = ok(at(body, OptLevel::O0));
    assert_eq!(network(&g), network(&ok(at(body, OptLevel::O1))), "the optimizer leaves it alone");
    let w = World::new(&g);
    let i = ok(tdl::import::import_for(&w.live, "imported", "main", target(), Level::Open, &Default::default()));
    for level in [OptLevel::O0, OptLevel::O1] {
        let policy = Options { level, ..Options::default() };
        let back = ok(native_at(&i.source, Level::Open, &policy).map_err(|mut d| {
            d.message += &format!("\n{}", i.source);
            d
        }));
        assert_eq!(network(&back.graph), network(&g), "{}\n{:#?}", i.source, i.report);
    }
    (g, w.live, i.source)
}

#[test]
fn an_output_above_the_first_needs_no_contract() {
    let body = r#"(let [many (td/audiodeviceinCHOP :id "many")
        last (td/mergeCHOP :id "last" :inputs [(port many 3) many (port many 1)])] (outputs :v last :w (port many 2)))"#;
    let (g, ..) = round(body);
    assert_eq!(named(&g, "last").inputs.iter().flatten().map(|w| w.out).collect::<Vec<_>>(), [3, 0, 1]);
    // Where a contract tells the number, it holds.
    assert_eq!(code(at(r#"(outputs :v (port (td/nullCHOP :id "n" :inputs [(td/constantCHOP :id "c")]) 1))"#, OptLevel::O0)), "E320");
    assert_eq!(code(at(r#"(outputs :v (port (td/waveCHOP :id "n") -1))"#, OptLevel::O0)), "E320");
}

#[test]
fn what_a_component_gives_is_not_judged_by_its_own_family() {
    // Nobody described what stands in these two, and their connectors may carry anything.
    let body = r#"(let [box (td/containerCOMP :id "box")
        a (td/nullTOP :id "a" :inputs [box])
        b (td/nullCHOP :id "b" :inputs [(port box 1)])
        c (td/nullTOP :id "c" :inputs [(external "theirs" td/baseCOMP)])
        d (td/nullTOP :id "d" :inputs [(external "other" COMP)])
        home (component (td/levelTOP :id "deep" :inputs [(port box 2)]))]
    (outputs :a a :b b :c c :d d :home home))"#;
    let g = ok(at(body, OptLevel::O0));
    assert_eq!(named(&g, "b").inputs[0].as_ref().map(|w| (w.src.as_str(), w.out)), Some(("main/box", 1)));
    // Through the border goes what the reader takes.
    assert!(g.nodes.iter().any(|n| n.name.starts_with("home/") && n.class == "inTOP"), "{:?}", g.nodes);
    // The same without the wire from an operator outside, which the model of the host does not have.
    round(
        r#"(let [box (td/containerCOMP :id "box") a (td/nullTOP :id "a" :inputs [box]) b (td/nullCHOP :id "b" :inputs [(port box 1)])] (outputs :a a :b b))"#,
    );
    // Neither does its class say how many connectors a component of the program has, and for what.
    round(
        r#"(let [a (td/constantTOP :id "a") b (td/constantTOP :id "b") w (component :class windowCOMP :inputs [b a] (td/crossTOP :id "x" :inputs [a b]))] (outputs :w w))"#,
    );
    let d = at(r#"(let [box (td/containerCOMP :id "box") home (component :inputs [(port box 1)] {:x (td/waveCHOP :id "x")})] (outputs :x (get home :x)))"#, OptLevel::O0)
        .unwrap_err();
    assert!(d.code == "E460" && d.message.contains("output 1"), "{d}");
}

#[test]
fn long_and_sparse_lists_of_inputs() {
    let long =
        r#"(let [xs (for [i (range 600) :key i] (td/constantCHOP :id (str "c" i)))] (outputs :v (td/mergeCHOP :id "m" :inputs xs)))"#;
    let (g, ..) = round(long);
    assert_eq!(named(&g, "m").inputs.len(), 600);
    let sparse = r#"(let [a (td/constantCHOP :id "a") m (td/switchCHOP :id "m" :inputs [(none) a (none) (none) a])] (outputs :v m))"#;
    let (g, _, source) = round(sparse);
    assert_eq!(named(&g, "m").inputs.iter().map(Option::is_some).collect::<Vec<_>>(), [false, true, false, false, true]);
    assert!(source.contains(":inputs [(none) a (none) (none) a]"), "{source}");
    // An operator with a known number of inputs still takes no more, and a missing source is found in every place.
    let many = r#"(let [xs (for [i (range 300) :key i] (td/constantCHOP :id (str "c" i)))] (outputs :v (td/lagCHOP :id "m" :inputs xs)))"#;
    assert_eq!(code(at(many, OptLevel::O0)), "E320");
    let mut g = ok(at(long, OptLevel::O0));
    let m = g.nodes.iter_mut().find(|n| n.name == "m").unwrap();
    m.inputs[500].as_mut().unwrap().src = "main/nothing".into();
    let d = g.check(target()).unwrap_err();
    assert!(d.message.contains("[500]") && d.message.contains("missing operator"), "{d}");
}

#[test]
fn loops_through_operators_that_wait_a_frame() {
    // A loop of wires, and one through a reference. Neither class has an adapter.
    let wires = r#"(let [start (td/constantCHOP :id "start")
        loop (rec [[fb CHOP] (td/feedbackCHOP :id "fb" :inputs [sum]) [sum CHOP] (td/mathCHOP :id "sum" :inputs [start fb])] {:sum sum})]
      (outputs :v (get loop :sum)))"#;
    let (_, _, source) = round(wires);
    assert!(source.contains("(rec [[") && source.contains(":inputs [sum]"), "{source}");
    let named_loop = r#"(let [start (td/gridPOP :id "start")
        loop (rec [[fb POP] (td/feedbackPOP :id "fb" :inputs [start] :targetpop (ref end)) [end POP] (td/nullPOP :id "end" :inputs [fb])] {:end end})]
      (outputs :v (get loop :end)))"#;
    let (_, _, source) = round(named_loop);
    assert!(source.contains(":targetpop (ref end)"), "{source}");
    // Every other loop is still an error.
    let other =
        r#"(outputs :v (get (rec [[a CHOP] (td/nullCHOP :id "a" :inputs [b]) [b CHOP] (td/nullCHOP :id "b" :inputs [a])] {:b b}) :b))"#;
    assert_eq!(code(at(other, OptLevel::O0)), "E410");
    // The simulator says that it does not know, whatever comes first.
    let p = ok(compile(&format!("(module t)\n(defpatch main []\n  {wires})")));
    let f = ok(ok(tdl::sim::Sim::new(&p, target())).step(&BTreeMap::new(), None, 1.0 / 60.0));
    assert_eq!(f.unsupported.len(), 1, "{f:?}");
}

const BODIES: &str = r#"(let [root (td/nullCOMP :id "root")
      arm (component :class geometryCOMP :initial :empty :under (ref root) :tx 1.0
            (let [tip (td/nullCOMP :id "tip") nail (td/geometryCOMP :id "nail" :under (ref tip))] {:nail nail}))
      hand (td/cameraCOMP :id "hand" :under (ref arm))
      frame (td/containerCOMP :id "frame")
      knob (td/sliderCOMP :id "knob" :under (ref frame))
      seen (td/lightCOMP :id "seen" :under (ref (external "theirs" td/geometryCOMP)))]
  (outputs :a hand :b knob :c seen))"#;

#[test]
fn components_stand_under_each_other() {
    let (g, live, source) = round(BODIES);
    let above = |n: &str| live.object(n).unwrap().params["@under"]["value"].clone();
    assert_eq!(["arm", "hand", "knob", "arm/nail", "seen"].map(above), ["root", "arm", "frame", "arm/tip", "theirs"]);
    assert!(source.contains(":under (ref root)") && source.contains(":under (ref tip)"), "{source}");
    assert!(g.check_components().is_ok());
    // The cook model knows the dependency, and that nobody can say what follows from it.
    let cook = ok(tdl::cook::contract::Contracts::parse(&read("schemas/cook/offline.json")));
    let r = tdl::cook::network::Reading {
        contracts: &cook,
        trust: tdl::cook::contract::Level::Inferred,
        assume: &Default::default(),
        flags: &Default::default(),
        inputs: &Default::default(),
        cooking: true,
    };
    let n = tdl::cook::network::Network::build(&g.direct(), &r);
    let d = n.deps.iter().find(|d| d.to == n.index["main/hand"]).expect("a dependency");
    assert_eq!((d.from, d.asks, d.tells), (n.index["main/arm/@"], tdl::cook::Tri::Maybe, tdl::cook::Tri::Maybe));
    let with = |body: &str| {
        at(
            &format!(r#"(let [a (td/geometryCOMP :id "a") p (td/containerCOMP :id "p") b (td/baseCOMP :id "b") {body}] (outputs :x x))"#),
            OptLevel::O0,
        )
    };
    for (body, want) in [
        (r#"x (td/baseCOMP :id "x" :under (ref a))"#, "E302"),
        (r#"x (td/nullTOP :id "x" :under (ref a))"#, "E302"),
        (r#"x (td/cameraCOMP :id "x" :under (ref p))"#, "E210"),
        (r#"x (td/cameraCOMP :id "x" :under a)"#, "E210"),
        (r#"x (td/cameraCOMP :id "x" :under (ref b))"#, "E210"),
        // Each stands above the other.
        (
            r#"y (rec [[x COMP] (td/nullCOMP :id "x" :under (ref z)) [z COMP] (td/nullCOMP :id "z" :under (ref x))] {:x x}) x (get y :x)"#,
            "E410",
        ),
        // No wire leaves a component.
        (r#"y (component {:in (td/nullCOMP :id "x" :under (ref a))}) x (get y :in)"#, "E320"),
        (r#"y (component {:in (td/nullCOMP :id "deep")}) x (td/nullCOMP :id "x" :under (ref (get y :in)))"#, "E320"),
        (r#"x (td/nullCOMP :id "x" :under (ref (external "/project1/far" td/nullCOMP)))"#, "E320"),
    ] {
        assert_eq!(code(with(body)), want, "{body}");
    }
}

#[test]
fn a_component_that_the_program_takes_from_under_another_one_is_free() {
    let mut w = World::new(&ok(at(BODIES, OptLevel::O0)));
    let free = ok(at(&BODIES.replace(" :under (ref arm)", ""), OptLevel::O0));
    let p = ok(w.sync(&free, &Default::default()));
    let ops = serde_json::to_value(&p.operations).unwrap();
    assert_eq!((p.operations.len(), &ops[0]["field"], &ops[0]["mode"]), (1, &"@under".into(), &"default".into()), "{ops}");
    assert!(!w.object("main/hand").params.contains_key("@under"));
    // A person puts it under another one. That is an edit like that of a parameter.
    w.object("main/hand").params.insert("@under".into(), serde_json::json!({"mode": "constant", "value": "root"}));
    let m = w.merge(&ok(at(BODIES, OptLevel::O0)), &Default::default());
    assert!(m.conflicts.iter().any(|c| c.field.as_deref() == Some("par.@under")), "{:?}", m.conflicts);
}

#[test]
fn a_group_names_its_parameters() {
    let d = at(r#"(outputs :v (td/geometryCOMP :id "g" :t [1.0 2.0 3.0]))"#, OptLevel::O0).unwrap_err();
    assert!(d.code == "E302" && d.fixes[0].message.contains(":tx :ty :tz"), "{d:?}");
}
