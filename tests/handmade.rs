//! Networks as people build them in TouchDesigner, through an import and back: components with any connectors, gaps, loops, and contents of every class.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tdl::graph::Graph;
use tdl::import::{Imported, import_for};
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::snapshot::{Object, Snapshot};

type Wires<'a> = &'a [Option<(&'a str, u64)>];

fn op(name: &str, class: &str, wires: Wires) -> Object {
    let inputs = wires.iter().map(|w| w.map_or(Value::Null, |(src, out)| json!({"src": src, "out": out}))).collect();
    Object {
        name: name.into(),
        class: class.into(),
        inputs,
        handle: Some(format!("h-{name}")),
        defaults_observed: true,
        ..Object::default()
    }
}

fn with(mut o: Object, param: &str, v: Value) -> Object {
    o.params.insert(param.into(), json!({"mode": "constant", "value": v}));
    o
}

fn at(o: Object, place: usize) -> Object {
    with(o, "connectorder", json!(place as f64))
}

/// A network that a person made and now hands over, all of it.
fn network(objects: Vec<Object>) -> Snapshot {
    let mut s = Snapshot::empty(ROOT, "p1", "s1", &target().catalog.build);
    s.adopting = objects.iter().filter(|o| !o.name.contains('/')).map(|o| o.name.clone()).collect();
    s.objects = objects;
    s
}

fn compiled(source: &str) -> tdl::diag::Res<Graph> {
    native_at(source, Level::Open, &Options { level: OptLevel::O0, ..Options::default() }).map(|n| n.graph)
}

/// Imports the network, compiles the source and plans it against the same network. Nothing may change there, and nothing may be missing in the program but `lost`.
#[track_caller]
fn same(what: &str, objects: Vec<Object>, lost: &[&str]) -> Imported {
    let live = network(objects);
    let i = ok(import_for(&live, "imported", "main", target(), Level::Open, &Default::default()));
    let g = ok(compiled(&i.source).map_err(|mut d| {
        d.message += &format!("\n{what}\n{}", i.source);
        d
    }));
    let none: BTreeSet<String> = lost.iter().map(|n| n.to_string()).collect();
    let missing: BTreeSet<String> =
        i.report.iter().filter(|r| r.contains("stays in the overlay")).map(|r| r.split(": ").next().unwrap().to_string()).collect();
    assert_eq!(missing, none, "{what}: {:#?}\n{}", i.report, i.source);
    let (keep, approve) = (Default::default(), Default::default());
    let p = ok(tdl::client::plan_change(&g, None, &live, &Default::default(), &keep, &approve, &Default::default(), target()));
    let plan = p.change.unwrap_or_else(|| panic!("{what}: {:?}\n{}", p.merged.map(|m| m.conflicts), i.source)).plan;
    let changes: Vec<_> = plan.operations.iter().filter(|o| !matches!(o, tdl::plan::Operation::AdoptNode { .. })).collect();
    assert!(changes.is_empty(), "{what}: {changes:?}\n{}", i.source);
    let taken: BTreeSet<String> = plan.adopted().into_iter().map(|x| x.1).collect();
    let all: BTreeSet<String> = live.objects.iter().map(|o| o.name.clone()).filter(|n| !none.contains(n)).collect();
    assert_eq!(taken, all, "{what}\n{}", i.source);
    i
}

/// For every family with In and Out operators: their classes, and one that gives such data and one that passes it on.
fn families() -> Vec<(&'static str, &'static str, String, String)> {
    let t = target();
    let all = ["CHOP", "TOP", "SOP", "POP", "DAT"].map(|f| {
        let class = |side: &str| t.adapters.lowering[&format!("{side} {f}")].class.as_str();
        let source = if f == "DAT" {
            "table"
        } else if f == "SOP" || f == "POP" {
            "grid"
        } else {
            "constant"
        };
        (class("enter"), class("leave"), format!("{source}{f}"), format!("null{f}"))
    });
    all.to_vec()
}

/// A component with one input and one output of every family, turned by `turn`. Bit k of `inputs` says that something is wired to input k, of `outputs` that something reads
/// output k. `step` is the distance between two places.
fn mixed(turn: usize, inputs: u32, outputs: u32, step: usize) -> Vec<Object> {
    let mut f = families();
    f.rotate_left(turn);
    let sources: Vec<String> = (0..f.len()).map(|k| format!("s{k}")).collect();
    let wires: Vec<Option<(&str, u64)>> = (0..f.len()).map(|k| (inputs >> k & 1 == 1).then_some((sources[k].as_str(), 0))).collect();
    let mut all = vec![op("box", "baseCOMP", &wires)];
    for (k, (enter, leave, source, pass)) in f.iter().enumerate() {
        all.push(op(&sources[k], source, &[]));
        all.push(at(op(&format!("box/in{k}"), enter, &[]), k * step));
        all.push(op(&format!("box/mid{k}"), pass, &[Some((&format!("box/in{k}"), 0))]));
        all.push(at(op(&format!("box/out{k}"), leave, &[Some((&format!("box/mid{k}"), 0))]), k * step));
        if outputs >> k & 1 == 1 {
            all.push(op(&format!("r{k}"), pass, &[Some(("box", k as u64))]));
        }
    }
    all
}

#[test]
fn a_component_keeps_its_connectors_of_every_family() {
    let all = (1 << families().len()) - 1;
    for turn in 0..families().len() {
        same("all of them", mixed(turn, all, all, 1), &[]);
        for k in 0..families().len() {
            same("one input is empty", mixed(turn, all & !(1 << k), all, 1), &[]);
            same("nobody reads one output", mixed(turn, all, all & !(1 << k), 1), &[]);
            same("only one of each", mixed(turn, 1 << k, 1 << k, 1), &[]);
        }
        same("places with gaps", mixed(turn, all, all, 3), &[]);
    }
    same("nothing is wired", mixed(0, 0, 0, 1), &[]);
}

#[test]
fn components_in_components_keep_theirs() {
    let w = |s: &'static str| Some((s, 0));
    let nested = |second: bool| {
        let read = if second { ("a/b", 1) } else { ("a/b", 0) };
        vec![
            op("t", "constantTOP", &[]),
            op("c", "constantCHOP", &[]),
            op("a", "baseCOMP", &[w("t"), w("c")]),
            at(op("a/in1", "inTOP", &[]), 0),
            at(op("a/in2", "inCHOP", &[]), 1),
            op("a/b", "containerCOMP", &[w("a/in2"), w("a/in1")]),
            at(op("a/b/in1", "inCHOP", &[]), 0),
            at(op("a/b/in2", "inTOP", &[]), 1),
            op("a/b/x", "nullCHOP", &[w("a/b/in1")]),
            op("a/b/y", "nullTOP", &[w("a/b/in2")]),
            at(op("a/b/out1", "outCHOP", &[w("a/b/x")]), 0),
            at(op("a/b/out2", "outTOP", &[w("a/b/y")]), 1),
            op("a/out1", if second { "outTOP" } else { "outCHOP" }, &[Some(read)]),
            op("z", if second { "nullTOP" } else { "nullCHOP" }, &[w("a")]),
        ]
    };
    same("the first output of the inner one", nested(false), &[]);
    same("the second output of the inner one", nested(true), &[]);
    let through = vec![
        op("t", "constantTOP", &[]),
        op("a", "baseCOMP", &[w("t")]),
        op("a/in1", "inTOP", &[]),
        op("a/out1", "outTOP", &[w("a/in1")]),
        op("z", "nullTOP", &[w("a")]),
    ];
    same("only passed on", through, &[]);
    let twice = vec![
        op("t", "constantTOP", &[]),
        op("a", "baseCOMP", &[w("t"), w("t")]),
        at(op("a/in1", "inTOP", &[]), 0),
        at(op("a/in2", "inTOP", &[]), 1),
        op("a/m", "compositeTOP", &[w("a/in1"), None, w("a/in2")]),
    ];
    same("one source at two connectors", twice, &[]);
    // What one component gives goes straight into another one, at a second place.
    let chain = vec![
        op("p", "baseCOMP", &[]),
        op("p/a", "constantTOP", &[]),
        op("p/b", "constantCHOP", &[]),
        at(op("p/out1", "outTOP", &[w("p/a")]), 0),
        at(op("p/out2", "outCHOP", &[w("p/b")]), 1),
        op("q", "baseCOMP", &[None, Some(("p", 1))]),
        at(op("q/in1", "inTOP", &[]), 0),
        at(op("q/in2", "inCHOP", &[]), 1),
        op("q/n", "nullCHOP", &[w("q/in2")]),
    ];
    same("from one component into another one", chain, &[]);
}

#[test]
fn a_component_in_a_loop_is_never_written_wrong() {
    let w = |s: &'static str| Some((s, 0));
    // The delayed reference stays as it is in the network, and everything else becomes source.
    let named = vec![
        op("s", "constantTOP", &[]),
        with(op("f", "feedbackTOP", &[w("s")]), "top", json!("z")),
        op("c", "baseCOMP", &[w("f")]),
        op("c/in1", "inTOP", &[]),
        op("c/l", "levelTOP", &[w("c/in1")]),
        op("c/out1", "outTOP", &[w("c/l")]),
        op("z", "nullTOP", &[w("c")]),
    ];
    let i = same("a feedback by name", named, &[]);
    assert!(i.source.contains(":top (keep-observed)") && i.source.contains("(td/levelTOP"), "{}", i.source);
    // A loop of wires has nothing that could stay, so the component is one operator in the source, and the report says so.
    let wires = vec![
        op("f", "feedbackCHOP", &[w("c")]),
        op("c", "baseCOMP", &[w("f")]),
        op("c/in1", "inCHOP", &[]),
        op("c/n", "nullCHOP", &[w("c/in1")]),
        op("c/out1", "outCHOP", &[w("c/n")]),
    ];
    let i = same("a feedback by wires", wires, &["c/in1", "c/n", "c/out1"]);
    assert!(i.report.iter().any(|r| r.starts_with("c: ") && r.contains("loop of wires")), "{:?}", i.report);
    // By hand both can be written: a member of `rec` may be what a component gives.
    let loops = r#"(module t)
(defpatch main []
  (let [s (td/constantTOP :id "s")
        all (rec [[f TOP] (td/feedbackTOP :id "f" :inputs [s] :top (ref z))
                  [c TOP] (get (component (let [l (td/levelTOP :id "l" :inputs [f])] {:l l})) :l)
                  [z TOP] (td/nullTOP :id "z" :inputs [c])] {:z z})]
    (outputs :z (get all :z))))"#;
    let g = ok(compiled(loops));
    assert_eq!(g.node("main/f").unwrap().params["top"], tdl::graph::Driver::Reference { target: "main/z".into() });
    // Without the delay it is a circle all the same.
    assert_eq!(code(compiled(&loops.replace(":inputs [s] :top (ref z)", ":inputs [z] :top (ref z)"))), "E410");
}

#[test]
fn an_in_or_out_operator_of_the_program_is_the_connector() {
    let g = |body: &str| {
        compiled(&format!("(module t)\n(defpatch main []\n  (let [t (td/constantTOP :id \"t\") c (td/constantCHOP :id \"c\") {body}))"))
    };
    let wires = |g: &Graph, id: &str| -> Vec<Value> {
        g.node(id).unwrap().inputs.iter().map(|w| w.as_ref().map_or(Value::Null, |w| json!([w.src, w.out]))).collect()
    };
    let n = ok(g(
        r#"box (component :inputs [(none) t c] (let [a (td/inCHOP :id "a" :connectorder 0.0) b (td/inTOP :id "b" :connectorder 4.0) x (td/nullTOP :id "x" :inputs [b])
        y (td/nullCHOP :id "y" :inputs [c]) o (td/outTOP :id "o" :inputs [x])] {:o o :y y})) z (td/nullTOP :id "z" :inputs [(get box :o)]) q (td/nullCHOP :id "q" :inputs [(get box :y)])] (outputs :z z :q q)"#,
    ));
    // The program names two. The compiler makes one more for `c`, after them, and one Out operator for `y` behind `o`.
    assert_eq!(wires(&n, "main/box/@"), [Value::Null, json!(["main/t", 0]), json!(["main/c", 0])]);
    assert_eq!((wires(&n, "main/z"), wires(&n, "main/q")), (vec![json!(["main/box/@", 0])], vec![json!(["main/box/@", 1])]));
    let place = |id: &str| n.node(id).unwrap().params["connectorder"].clone();
    assert_eq!(place("main/box/@/in/c"), tdl::graph::Driver::Constant { value: json!(5.0) });
    assert_eq!(n.nodes.iter().filter(|x| x.class.starts_with("in") || x.class.starts_with("out")).count(), 5);
    for (body, code_, word) in [
        // Nobody says what the empty connector takes.
        (r#"box (component :inputs [(none) t] (td/nullTOP :id "x" :inputs [t]))] (outputs :b box)"#, "E211", "no In operator"),
        (r#"box (component :inputs [t t] (td/nullTOP :id "x" :inputs [t]))] (outputs :b box)"#, "E202", "twice"),
        (r#"box (component :inputs [c] (td/inTOP :id "a"))] (outputs :b box)"#, "E320", "takes a TOP wire, found CHOP"),
        // Names that differ only in zeros, a place that is computed, and a new connector beside such a place: nobody knows the order.
        (
            r#"box (component :inputs [t] (let [a (td/inTOP :id "a1") b (td/inTOP :id "a01")] {:a a :b b}))] (outputs :a (get box :a) :b (get box :b))"#,
            "E320",
            ":connectorder",
        ),
        (
            r#"box (component :inputs [t] (let [a (td/inTOP :id "a" :connectorder (opaque :expression "me.digits")) b (td/inTOP :id "b")] {:a a :b b}))] (outputs :a (get box :a) :b (get box :b))"#,
            "E320",
            ":connectorder",
        ),
        (
            r#"box (component (let [a (td/inTOP :id "a" :connectorder (opaque :expression "me.digits")) n (td/nullCHOP :id "n" :inputs [c])] {:a a :n n}))] (outputs :n (get box :n))"#,
            "E320",
            ":connectorder",
        ),
    ] {
        let d = g(body).unwrap_err();
        assert!(d.code == code_ && format!("{d:?}").contains(word), "{body}: {d:?}");
    }
    // While nothing is wired there, it does not matter.
    ok(g(r#"box (component (let [a (td/inTOP :id "a1") b (td/inTOP :id "a01")] {:a a :b b}))] (outputs :a (get box :a) :b (get box :b))"#));
    // Another reader in front moves none of the connectors that the program names.
    let more = ok(g(
        r#"box (component :inputs [(none) t] (let [n (td/nullCHOP :id "n" :inputs [c]) a (td/inCHOP :id "a" :connectorder 0.0) b (td/inTOP :id "b" :connectorder 1.0) x (td/nullTOP :id "x" :inputs [b])] {:x x :n n}))]
        (outputs :x (get box :x) :n (get box :n))"#,
    ));
    assert_eq!(wires(&more, "main/box/@"), [Value::Null, json!(["main/t", 0]), json!(["main/c", 0])]);
}

/// Every class of component holds what a person puts into it, except those of which TouchDesigner is known to decide that itself.
#[test]
fn every_component_that_keeps_its_contents_can_be_filled() {
    let t = target();
    let c = ok(tdl::resolve::Contracts::parse(&read("schemas/contracts.json")));
    for class in t.catalog.classes.iter().filter(|(_, k)| k.family == "COMP").map(|(n, _)| n) {
        let body =
            format!("(module t)\n(defpatch main [] (let [x (component :class {class} (td/constantCHOP :id \"a\"))] (outputs :x x)))");
        let own = t.contents(class).filter(|k| k.contents == tdl::resolve::Contents::Own);
        match own {
            Some(k) => {
                assert_eq!(k.evidence, tdl::resolve::Proof::Confirmed, "{class}");
                assert!(compiled(&body).unwrap_err().message.contains("TouchDesigner decides"), "{class}");
            }
            None => {
                ok(compiled(&body));
                same(class, vec![op("x", class, &[]), op("x/a", "constantCHOP", &[]), op("x/b", "nullCHOP", &[Some(("x/a", 0))])], &[]);
            }
        }
    }
    assert!(
        ["gltfoutCOMP", "sharedmeminCOMP", "sharedmemoutCOMP"]
            .iter()
            .all(|n| t.contents(n).is_some_and(|k| k.contents == tdl::resolve::Contents::Program))
    );
    // A guess is not enough to refuse a network.
    let mut v: Value = serde_json::from_str(&read("schemas/contracts.json")).unwrap();
    let row = v["components"].as_array_mut().unwrap().iter_mut().find(|r| r["contents"] == "own").unwrap();
    row["evidence"] = json!("inferred");
    assert_eq!(code(tdl::resolve::Contracts::parse(&v.to_string())), "E401");
    assert!(c.components.iter().any(|k| k.contents == tdl::resolve::Contents::Own));
}

#[test]
fn a_limit_of_the_reader_is_not_a_fault_of_the_document() {
    let doc = |n: u64, twice: bool| {
        let wire = json!({"index": n, "source": "a"});
        let inputs = if twice { json!([wire, wire]) } else { json!([wire]) };
        json!({"format": "tdxn", "version": "2.2", "generator": "test", "td_build": target().catalog.build, "network_path": ROOT, "options": {"include_dat_content": true},
            "operators": [{"name": "a", "type": "constantTOP"}, {"name": "m", "type": "compositeTOP", "inputs": inputs}]})
    };
    ok(tdl::tdxn::read(&doc(4095, false), "main", target()));
    let of = |d: &Value| [tdl::tdxn::read(d, "main", target()).map(|_| ()), tdl::tdxn::validate(d, target()).map(|_| ())].map(|r| code(r));
    assert_eq!((of(&doc(4096, false)), of(&doc(3, true))), (["E460", "E460"].map(String::from), ["E320", "E320"].map(String::from)));
}

/// What TouchDesigner would change without a word is said before anything is sent.
#[test]
fn a_gap_that_touchdesigner_closes_is_named() {
    let said = |class: &str, wires: &str| {
        let text = format!(
            "(module t)\n(defpatch main []\n  (let [t (td/constantTOP :id \"t\")] (outputs :v (td/{class} :id \"x\" :inputs [{wires}]))))"
        );
        let l = ok(native_at(&text, Level::Open, &Options::default())).logical;
        l.warnings.iter().filter(|w| w.message.contains("closes such gaps")).map(|w| w.message.clone()).collect::<Vec<_>>()
    };
    assert!(said("compositeTOP", "t (none) t")[0].contains("input 1 of main/x is empty"));
    // One after the last wire is no gap, and an operator with fixed inputs keeps an empty one.
    assert_eq!((said("compositeTOP", "t t (none)"), said("crossTOP", "(none) t")), (vec![], vec![]));
}

/// What stands at the inputs of an operator, as id and output.
fn inputs(g: &Graph, id: &str) -> Vec<Option<(String, u32)>> {
    g.node(id).unwrap_or_else(|| panic!("{id}")).inputs.iter().map(|w| w.as_ref().map(|w| (w.src.clone(), w.out))).collect()
}

fn from(id: &str, out: u32) -> Vec<Option<(String, u32)>> {
    vec![Some((id.into(), out))]
}

/// Only a wire that leaves a component goes through its connector.
#[test]
fn neighbours_read_an_out_operator_itself() {
    let g = ok(compiled(
        r#"(module t)
(defpatch main []
  (let [box (component :id "box"
          (let [s (td/constantTOP :id "s") out (td/outTOP :id "o" :inputs [s]) near (td/nullTOP :id "near" :inputs [out])
                deep (component :id "deep" (let [x (td/nullTOP :id "x" :inputs [out]) last (td/outTOP :id "p" :inputs [x]) y (td/nullTOP :id "y" :inputs [last])] {:p last :y y}))
                up (td/nullTOP :id "up" :inputs [(get deep :p)]) second (td/outTOP :id "q" :inputs [(get deep :p)] :connectorder 1.0)]
            {:o out :q second :near near :up up :y (get deep :y)}))
        a (td/nullTOP :id "a" :inputs [(get box :o)]) b (td/nullTOP :id "b" :inputs [(get box :q)]) c (td/nullTOP :id "c" :inputs [(get box :near)])]
    (outputs :a a :b b :c c)))"#,
    ));
    let (bx, deep) = ("main/box/@", "main/box/@/deep/@");
    assert_eq!(inputs(&g, "main/box/@/near"), from("main/box/@/o", 0));
    // Into a component it goes from the same operator, not from the outside of the one around both.
    assert_eq!(inputs(&g, deep), from("main/box/@/o", 0));
    assert_eq!(inputs(&g, "main/box/@/deep/@/y"), from("main/box/@/deep/@/p", 0));
    assert_eq!((inputs(&g, "main/box/@/up"), inputs(&g, "main/box/@/q")), (from(deep, 0), from(deep, 0)));
    assert_eq!((inputs(&g, "main/a"), inputs(&g, "main/b"), inputs(&g, "main/c")), (from(bx, 0), from(bx, 1), from(bx, 2)));
    let w = |s: &'static str| Some((s, 0));
    let read = vec![
        op("box", "baseCOMP", &[]),
        op("box/s", "constantTOP", &[]),
        op("box/out1", "outTOP", &[w("box/s")]),
        op("box/near", "nullTOP", &[w("box/out1")]),
        with(op("box/by", "feedbackTOP", &[w("box/near")]), "top", json!("out1")),
        op("z", "nullTOP", &[w("box")]),
    ];
    let named = same("an Out operator that a neighbour reads", read.clone(), &[]);
    assert!(named.source.contains("(td/outTOP :id \"out1\""), "{}", named.source);
    // Only a parameter names it.
    let by: Vec<Object> = read
        .into_iter()
        .filter(|o| o.name != "box/near")
        .map(|mut o| {
            o.inputs.iter_mut().filter(|w| w["src"] == "box/near").for_each(|w| w["src"] = json!("box/s"));
            o
        })
        .collect();
    same("an Out operator that a parameter names", by, &[]);
}

#[test]
fn connectors_stand_in_the_order_of_touchdesigner() {
    // Different places are different, however near. A new connector comes after all of them.
    let g = ok(compiled(
        r#"(module t)
(defpatch main []
  (let [t (td/constantTOP :id "t") c (td/constantCHOP :id "c") d (td/constantDAT :id "d")
        box (component :id "box" :inputs [t c]
          (let [z (td/inTOP :id "z" :connectorder 0.1) a (td/inCHOP :id "a" :connectorder 0.9) n (td/nullDAT :id "n" :inputs [d])] {:z z :a a :n n}))]
    (outputs :z (get box :z) :a (get box :a) :n (get box :n))))"#
            .replace("constantDAT", "textDAT")
            .as_str(),
    ));
    let all: Vec<_> = ["main/t", "main/c", "main/d"].iter().flat_map(|s| from(s, 0)).collect();
    assert_eq!(inputs(&g, "main/box/@"), all);
    assert_eq!(g.node("main/box/@/in/d").unwrap().params["connectorder"], tdl::graph::Driver::Constant { value: json!(1.0) });
    // As TouchDesigner 2025.33230 told it for operators that were made in another order.
    let told = ["B", "Z", "a", "a2", "a10", "b", "in1", "in2", "in10", "x_1"];
    let mut list: Vec<(Option<f64>, &str, ())> = told.iter().rev().map(|n| (Some(0.0), *n, ())).collect();
    assert!(tdl::graph::in_order(&mut list));
    assert_eq!(list.iter().map(|x| x.1).collect::<Vec<_>>(), told);
    let known = |list: &[(Option<f64>, &str)]| tdl::graph::in_order(&mut list.iter().map(|x| (x.0, x.1, ())).collect::<Vec<_>>());
    assert!(known(&[(None, "a")]) && known(&[(Some(0.1), "a1"), (Some(0.9), "a01")]) && known(&[(Some(-0.0), "b"), (Some(0.0), "a")]));
    assert!(!known(&[(Some(0.0), "a1"), (Some(0.0), "a01")]) && !known(&[(None, "a"), (Some(0.0), "b")]));
    // Twelve connectors that a person made without a word about their places, each with a source of its own.
    let names: Vec<[String; 3]> = (1..=12).map(|k| [format!("s{k}"), format!("box/in{k}"), format!("box/n{k}")]).collect();
    let wires: Vec<Option<(&str, u64)>> = names.iter().map(|n| Some((n[0].as_str(), 0))).collect();
    let mut all = vec![op("box", "baseCOMP", &wires)];
    for [s, i, n] in &names {
        all.extend([op(s, "constantTOP", &[]), op(i, "inTOP", &[]), op(n, "nullTOP", &[Some((i, 0))])]);
    }
    same("in1 to in12", all, &[]);
    // Where nobody knows the order, the component stays one operator.
    let zeros = vec![
        op("t", "constantTOP", &[]),
        op("box", "baseCOMP", &[Some(("t", 0))]),
        op("box/in1", "inTOP", &[]),
        op("box/in01", "inTOP", &[]),
        op("box/n", "nullTOP", &[Some(("box/in1", 0))]),
    ];
    let i = same("zeros before a number", zeros, &["box/in1", "box/in01", "box/n"]);
    assert!(i.report.iter().any(|r| r.starts_with("box: ") && r.contains("order")), "{:?}", i.report);
}

#[test]
fn an_output_that_no_operator_can_have_is_an_error() {
    let of = |what: &str, k: &str| {
        code(compiled(&format!(
            "(module t)\n(defpatch main []\n  (let [x {what}] (outputs :v (td/nullTOP :id \"n\" :inputs [(port x {k})]))))"
        )))
    };
    for what in ["(external \"a\" td/baseCOMP)", "(td/constantTOP :id \"x\")", "(external \"a\" TOP)"] {
        // 4294967296 would be the first output again if it were cut to 32 bits.
        for k in ["-1", "4294967296", "4294967297", "9223372036854775807"] {
            assert_eq!(of(what, k), "E320", "{what} {k}");
        }
    }
}
