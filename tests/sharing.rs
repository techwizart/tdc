//! Combined and shared operators: exact arithmetic on the native graph, and the meaning of manual edits.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::compiler::{Job, Native};
use tdl::expand::Budget;
use tdl::graph::{Driver, Graph};
use tdl::lower::{Level, Policy};
use tdl::native_sim::NativeSim;
use tdl::optimizer::{OptLevel, Options, Report};
use tdl::scalar::Lit;
use tdl::sim::{Sim, Val};
use tdl::sync::{Choice, Decisions, optimizer_options};

fn build_at(text: &str, o: &Options, level: Level) -> Native {
    let libs = BTreeMap::new();
    let assets: BTreeMap<String, String> = BTreeMap::new();
    let job = Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict: false };
    ok(job.native_with(&Policy { level, rules: vec![], assets: &assets }, ROOT, o))
}

fn build(text: &str, o: &Options) -> Native {
    build_at(text, o, Level::Open)
}

fn o1() -> Options {
    Options { level: OptLevel::O1, ..Default::default() }
}

fn text(body: &str) -> String {
    format!("(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n  {body})")
}

fn report(n: &Native) -> &Report {
    n.logical.optimization.as_ref().expect("O1 has a report")
}

fn count(n: &Native, rule: &str) -> usize {
    report(n).statistics.get(rule).copied().unwrap_or(0)
}

fn why(n: &Native, rule: &str) -> Vec<String> {
    report(n).skipped.iter().filter(|s| s.rule == rule).map(|s| format!("{}: {}", s.id, s.reason)).collect()
}

fn ids(g: &Graph) -> BTreeSet<String> {
    g.nodes.iter().map(|n| n.id.clone()).collect()
}

const SAMPLES: [f32; 15] =
    [0.0, -0.0, 1.0, -1.0, 0.1, -2.5, 1.7, 3.3333333, 1e-45, 1e-38, f32::MAX, f32::MIN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

fn equal(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Lit(Lit::F32(x)), Val::Lit(Lit::F32(y))) => x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan(),
        _ => a == b,
    }
}

/// Runs two native graphs on the same frames. Every output, and every operator that both have and that does not hold
/// an intermediate result of its own, must agree bit for bit.
fn same_network(a: &Graph, b: &Graph, frames: &[(f32, f32)]) -> Result<(), String> {
    let (mut s, mut t) = (NativeSim::new(a, target()), NativeSim::new(b, target()));
    let shape = |v: &Val| if let Val::Unsupported(_) = v { Val::Unsupported(String::new()) } else { v.clone() };
    for (i, (x, y)) in frames.iter().enumerate() {
        let inputs = BTreeMap::from([("main/x".to_string(), *x), ("main/y".to_string(), *y)]);
        let (f, g) = (s.step(&inputs, 1.0 / 60.0), t.step(&inputs, 1.0 / 60.0));
        for (k, w) in &g {
            let Some(v) = f.get(k) else { return Err(format!("{k} exists only in the second graph")) };
            if !equal(&shape(v), &shape(w)) {
                return Err(format!("frame {i}, x={x} y={y}: {k} = {v:?}, optimized {w:?}"));
            }
        }
        for (k, wires) in &a.outputs {
            let other = b.outputs.iter().find(|o| o.0 == *k).ok_or(format!("output {k} is missing"))?;
            for (v, w) in wires.iter().zip(&other.1) {
                if !equal(&shape(&f[&v.src]), &shape(&g[&w.src])) {
                    return Err(format!("frame {i}, x={x} y={y}: output {k} = {:?}, optimized {:?}", f[&v.src], g[&w.src]));
                }
            }
        }
    }
    Ok(())
}

fn samples() -> Vec<(f32, f32)> {
    SAMPLES.iter().flat_map(|x| SAMPLES.iter().map(|y| (*x, *y))).collect()
}

/// Builds both levels and compares them.
fn both(body: &str) -> (Native, Native) {
    let (a, b) = (build(&text(body), &Options::default()), build(&text(body), &o1()));
    same_network(&a.graph, &b.graph, &samples()).unwrap_or_else(|m| panic!("{body}: {m}"));
    (a, b)
}

// ---- combining

#[test]
fn operators_are_combined_only_where_the_result_is_exact() {
    for (e, before, after) in [
        ("(* (abs x) 2.2)", 2, 1),
        ("(+ (abs x) 1.1)", 2, 1),
        ("(* (- x) 2.2)", 2, 1),
        ("(* (+ x y) 0.3)", 2, 1),
        ("(+ (* x y) 1.1)", 2, 1),
        ("(* (- x y) 2.2)", 2, 1),
        ("(+ (/ x y) 1.1)", 2, 1),
        ("(* (max x y) 2.2)", 2, 1),
        // A constant operand needs no operator of its own.
        ("(- 1.0 x)", 2, 1),
        ("(- 1.0 (abs x))", 3, 2),
    ] {
        let (a, b) = both(&format!("(outputs :r {e})"));
        assert_eq!((a.graph.nodes.len() - 2, b.graph.nodes.len() - 2), (before, after), "{e}: {:?}", report(&b).skipped);
    }
}

#[test]
fn two_roundings_are_never_folded_into_one() {
    for e in
        ["(+ (* x 2.2) 1.1)", "(* (+ x 1.1) 2.2)", "(+ (+ x 1.1) 2.2)", "(* (* x 2.2) 0.3)", "(+ (* (+ x y) 2.2) 1.1)", "(* (- 1.0 x) 2.2)"]
    {
        let (_, b) = both(&format!("(outputs :r {e})"));
        assert!(why(&b, "fuse-operators").iter().any(|w| w.contains("rounds only once")), "{e}: {:?}", report(&b).skipped);
    }
    // The measured model shows the difference that the rule avoids.
    let g = build(&text("(outputs :r (+ (* x 2.2) 1.1))"), &Options::default()).graph;
    let mut one = g.clone();
    let scale = one.nodes.iter().find(|n| n.id == "main/r/mul" || n.params.contains_key("gain")).unwrap().clone();
    let sum = one.nodes.iter_mut().find(|n| n.params.contains_key("postoff")).unwrap();
    sum.params.extend(scale.params);
    sum.inputs = scale.inputs;
    let frames: Vec<_> = (1..200).map(|i| (i as f32 * 0.0137, 0.0)).collect();
    assert!(same_network(&g, &one, &frames).is_err());
}

#[test]
fn an_adapter_without_the_measurement_combines_less() {
    let mut a = target().adapters.clone();
    for k in a.classes.values_mut() {
        if let Some(tdl::rules::Model::Combine { fold_rounds, .. }) = &mut k.model {
            *fold_rounds = false;
        }
    }
    let t = ok(tdl::schema::Target::new(target().catalog.clone(), a));
    let (libs, assets) = (BTreeMap::new(), BTreeMap::<String, String>::new());
    let go = |body: &str| {
        let text = text(body);
        let job =
            Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: &t, budget: Budget::default(), strict: false };
        ok(job.native_with(&Policy { level: Level::Open, rules: vec![], assets: &assets }, ROOT, &o1()))
    };
    assert_eq!(count(&go("(outputs :r (* (+ x y) 2.0))"), "fuse-operators"), 0);
    // Selecting an operand and changing a sign are exact in any precision.
    assert_eq!(count(&go("(outputs :r (* (max x y) 2.0))"), "fuse-operators"), 1);
    assert_eq!(count(&go("(outputs :r (* (abs x) 2.0))"), "fuse-operators"), 1);
}

#[test]
fn a_value_with_other_readers_is_not_absorbed() {
    let (_, b) = both("(let [s (+ x y) a (* s 2.0) b (+ s 1.0)] (outputs :a a :b b))");
    assert!(why(&b, "fuse-operators").iter().any(|w| w.contains("main/s/add has 2 readers")), "{:?}", report(&b).skipped);
    let (_, b) = both("(let [s (+ x y) a (* s 2.0)] (outputs :a a :s s))");
    assert!(why(&b, "fuse-operators").iter().any(|w| w.contains("output of the patch")));
    let (_, b) = both("(let [s (+ x y) a (* s 2.0) t (td/constantTOP :id \"t\" :colorr s)] (outputs :a a :t t))");
    assert!(b.graph.node("main/s/add").is_some());
}

// ---- sharing

#[test]
fn equal_computations_share_one_operator() {
    let (a, b) = both("(let [a (abs (- x y)) b (abs (- x y)) p (* a y) q (+ b x)] (outputs :p p :q q))");
    assert_eq!((a.graph.nodes.len(), b.graph.nodes.len()), (8, 6), "{:?}", ids(&b.graph));
    let o = b.graph.optimized.as_ref().unwrap();
    assert_eq!(o.shared["main/a/abs"], ["main/b/abs"]);
    assert_eq!(o.moved["main/b/abs"], "main/a/abs");
    // Provenance names both values, and an edit has no single literal to go to.
    let logical: BTreeSet<&String> = b.origins.find("main/a/abs", None).iter().flat_map(|e| &e.logical).collect();
    assert!(logical.contains(&"main/b/abs".to_string()) && !b.origins.find("main/b/abs", None).is_empty());
    assert!(b.origins.entries.iter().filter(|e| e.physical == "main/a/abs").all(|e| e.inverse.is_none()));
    // At O0 each factor has its own literal. A shared factor has two, so none can take an edit.
    let (a, b) = both(TWINS);
    let inverse = |n: &Native| n.origins.find("main/a/mul", Some("par.gain")).iter().filter(|e| e.inverse.is_some()).count();
    assert_eq!((inverse(&a), inverse(&b)), (1, 0));
    // Constants that belong to equal operators go with them.
    let (a, b) = both("(let [a (max x 0.5) b (max x 0.5) p (* a y) q (+ b y)] (outputs :p p :q q))");
    assert_eq!((a.graph.nodes.len(), b.graph.nodes.len()), (8, 6));
}

#[test]
fn different_computations_stay_apart() {
    for (a, b) in [
        ("(max x 0.0)", "(max x -0.0)"),
        ("(- x y)", "(- y x)"),
        ("(* x 2.0)", "(* x 2.0000002)"),
        ("(min x y)", "(max x y)"),
        ("(+ x y)", "(+ y x)"),
    ] {
        let (_, n) = both(&format!("(let [a {a} b {b} p (* a y) q (+ b x)] (outputs :p p :q q))"));
        assert_eq!(count(&n, "common-subexpression"), 0, "{a} {b}");
    }
}

#[test]
fn state_authored_operators_and_outputs_are_never_shared() {
    let lag = "(lag (abs x) :key \"KEY\" :attack (seconds 0.1) :release (seconds 0.2))";
    let (_, b) = both(&format!("(let [a {} b {}] (outputs :p (* a y) :q (+ b y)))", lag.replace("KEY", "one"), lag.replace("KEY", "two")));
    assert_eq!(b.graph.nodes.iter().filter(|n| n.state_id.is_some()).count(), 2);
    assert_eq!(count(&b, "common-subexpression"), 1, "their equal inputs are shared");
    let (a, b) = both("(outputs :p (* x 2.0) :q (* x 2.0))");
    assert_eq!(a.graph.nodes.len(), b.graph.nodes.len());
    assert!(why(&b, "common-subexpression").iter().any(|w| w.contains("output of the patch")));
    let authored = text(
        "(let [k (td/constantCHOP :id \"k\" :const0value 1.0) a (td/mathCHOP :id \"a\" :inputs [k] :gain 2.0) b (td/mathCHOP :id \"b\" :inputs [k] :gain 2.0)] (outputs :a a :b b))",
    );
    let (a, b) = (build(&authored, &Options::default()), build(&authored, &o1()));
    assert_eq!(a.graph.nodes, b.graph.nodes);
}

#[test]
fn a_parameter_follows_the_shared_operator() {
    let body = "(let [a (abs (- x y)) b (abs (- x y)) t (td/constantTOP :id \"t\" :colorr a :colorg b)] (outputs :t t))";
    for level in [Level::Native, Level::Open] {
        let b = build_at(&text(body), &o1(), level);
        let t = b.graph.node("main/t").unwrap();
        assert_eq!((t.params["colorr"].follows(), t.params["colorg"].follows()), (Some("main/a/abs"), Some("main/a/abs")));
        if let Driver::Expression { expr, .. } = &t.params["colorg"] {
            assert_eq!(expr, "op('a_abs')[0]");
        }
    }
}

#[test]
fn sharing_comes_after_combining() {
    // Shared first, the difference could enter neither product and three operators would be left.
    let (_, b) = both("(let [p (* (- x y) 2.0) q (* (- x y) 3.0)] (outputs :p p :q q))");
    assert_eq!(b.graph.nodes.len(), 4);
    // Sharing the products leaves one reader for the difference.
    let (_, b) = both("(let [s (- x y) p (* s 2.0) q (* s 2.0) r (+ p y) u (* q y)] (outputs :r r :u u))");
    assert_eq!((count(&b, "common-subexpression"), count(&b, "fuse-operators")), (1, 1), "{:?}", ids(&b.graph));
}

#[test]
fn results_are_deterministic_and_final() {
    let body =
        "(let [a (* (abs (- x y)) 2.0) b (* (abs (- x y)) 2.0) c (- 1.0 a) d (- 1.0 b)] (outputs :p (* c y) :q (+ d y) :r (max a 0.5)))";
    let (n, m) = (build(&text(body), &o1()), build(&text(body), &o1()));
    assert_eq!((json!(n.graph), json!(n.origins), json!(report(&n))), (json!(m.graph), json!(m.origins), json!(report(&m))));
    // The confirmed network does not change the result.
    let w = World::start(&n.graph, true);
    let again = build(&text(body), &optimizer_options(OptLevel::O1, None, Some(&w.base), &Decisions::new()));
    assert_eq!(again.graph, n.graph);
}

// ---- synchronization

/// Builds against the confirmed network, as the command line does.
fn at(w: &World, level: OptLevel, body: &str, d: &Decisions) -> Native {
    build(&text(body), &optimizer_options(level, None, Some(&w.base), d))
}

const TWINS: &str = "(let [a (* x 2.0) b (* x 2.0) p (* a y) q (+ b y)] (outputs :p p :q q))";

#[test]
fn an_edit_of_a_shared_operator_needs_a_decision() {
    let mut w = World::start(&build(&text(TWINS), &o1()).graph, true);
    w.edit("main/a/mul", "gain", 3.0);
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    let m = w.merge(&n.graph, &Decisions::new());
    let [c] = &m.conflicts[..] else { panic!("{:?}", m.conflicts) };
    assert_eq!((c.code.as_str(), c.address().as_str(), &c.shares[..]), ("E521", "main/a/mul#par.gain", &["main/b/mul".to_string()][..]));
    // `source` restores the operator.
    let d = Decisions::from([(c.address(), Choice::Source)]);
    let n = at(&w, OptLevel::O1, TWINS, &d);
    let p = ok(w.sync(&n.graph, &d));
    assert_eq!((p.operations.len(), w.value("main/a/mul", "gain")), (1, 2.0));
    // `live` gives the edit to one value; the other gets an operator with the value of the program.
    w.edit("main/a/mul", "gain", 3.0);
    let d = Decisions::from([(c.address(), Choice::Live)]);
    let n = at(&w, OptLevel::O1, TWINS, &d);
    let p = ok(w.sync(&n.graph, &d));
    assert_eq!((w.value("main/a/mul", "gain"), w.value("main/b/mul", "gain")), (3.0, 2.0));
    assert_eq!(p.changes()["delete"], 0);
    // It stays so without the decision, and giving the field back unites them again.
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty());
    w.base.overrides.release("main/a/mul", "par.gain");
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    assert!(n.graph.node("main/b/mul").is_none());
}

#[test]
fn a_shared_field_that_the_program_changed_too_is_reported_once() {
    let mut w = World::start(&build(&text(TWINS), &o1()).graph, true);
    w.edit("main/a/mul", "gain", 3.0);
    let both = TWINS.replace("2.0", "4.0");
    let n = at(&w, OptLevel::O1, &both, &Decisions::new());
    let m = w.merge(&n.graph, &Decisions::new());
    assert_eq!(m.conflicts.iter().map(|c| c.code.as_str()).collect::<Vec<_>>(), ["E521"]);
    let d = Decisions::from([(m.conflicts[0].address(), Choice::Live)]);
    let n = at(&w, OptLevel::O1, &both, &d);
    ok(w.sync(&n.graph, &d));
    assert_eq!((w.value("main/a/mul", "gain"), w.value("main/b/mul", "gain")), (3.0, 4.0));
}

#[test]
fn settings_that_the_program_does_not_control_are_ambiguous_too() {
    let mut w = World::start(&build(&text(TWINS), &o1()).graph, true);
    w.edit("main/a/mul", "postoff", 1.0);
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    let m = w.merge(&n.graph, &Decisions::new());
    assert_eq!(m.conflicts.iter().map(|c| (c.code.as_str(), c.address())).collect::<Vec<_>>(), [("E521", "main/a/mul#par.postoff".into())]);
    let d = Decisions::from([("main/a/mul#par.postoff".to_string(), Choice::Live)]);
    let n = at(&w, OptLevel::O1, TWINS, &d);
    ok(w.sync(&n.graph, &d));
    assert!(!w.object("main/b/mul").params.contains_key("postoff") && w.value("main/a/mul", "postoff") == 1.0);
    // The manual setting keeps them apart from now on.
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty());
}

#[test]
fn a_deleted_or_renamed_shared_operator() {
    let mut w = World::start(&build(&text(TWINS), &o1()).graph, true);
    // The host prints the new name in every wire.
    let old = std::mem::replace(&mut w.object("main/a/mul").name, "mine".into());
    w.live.objects.iter_mut().flat_map(|o| &mut o.inputs).filter(|i| i["src"] == json!(old)).for_each(|i| i["src"] = json!("mine"));
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    ok(w.sync(&n.graph, &Decisions::new()));
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    assert!(n.graph.node("main/b/mul").is_none(), "a name says nothing about the value");
    assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty());
    assert_eq!(w.object("main/a/mul").name, "mine");
    w.live.objects.retain(|o| o.logical_id.as_deref() != Some("main/a/mul"));
    w.live.objects.iter_mut().flat_map(|o| &mut o.inputs).filter(|i| i["src"] == json!("mine")).for_each(|i| *i = Value::Null);
    let m = w.merge(&n.graph, &Decisions::new());
    assert!(m.conflicts.iter().any(|c| c.code == "E521" && c.address() == "main/a/mul"), "{:?}", m.conflicts);
}

#[test]
fn diverging_definitions_split_and_meet_again() {
    let one = build(&text(TWINS), &o1());
    let mut w = World::start(&one.graph, true);
    let edited = TWINS.replace("b (* x 2.0)", "b (* x 2.5)");
    let n = at(&w, OptLevel::O1, &edited, &Decisions::new());
    let p = ok(w.sync(&n.graph, &Decisions::new()));
    let c = p.changes();
    assert_eq!((c["create"], c["delete"], c["set"], c["wire"]), (1, 0, 0, 1), "{:?}", p.operations);
    let n = at(&w, OptLevel::O1, TWINS, &Decisions::new());
    let p = ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!((p.changes()["create"], p.changes()["delete"]), (0, 1));
    assert_eq!(n.graph, one.graph);
}

#[test]
fn a_new_equal_value_does_not_move_the_shared_operator() {
    let mut w = World::start(&build(&text("(let [m (* x 2.0) p (* m y)] (outputs :p p))"), &o1()).graph, true);
    // `a` would win by name alone.
    let more = "(let [m (* x 2.0) p (* m y) a (* x 2.0) q (+ a y)] (outputs :p p :q q))";
    let n = at(&w, OptLevel::O1, more, &Decisions::new());
    let p = ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!((p.changes()["create"], p.changes()["delete"]), (1, 0), "{:?}", p.operations);
    assert!(n.graph.node("main/a/mul").is_none());
}

const PAIR: &str = "(let [s (+ x y) h (* s 2.0)] (outputs :h h))";

#[test]
fn an_edit_of_a_combined_operator_finds_its_value() {
    let one = build(&text(PAIR), &o1());
    assert_eq!(one.graph.nodes.len(), 3);
    let mut w = World::start(&one.graph, true);
    w.edit("main/h/mul", "gain", 3.0);
    for _ in 0..2 {
        let n = at(&w, OptLevel::O1, PAIR, &Decisions::new());
        assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty(), "the operator stays combined");
    }
    // A second reader of the sum takes the pair apart. The manual factor stays with the product.
    let more = "(let [s (+ x y) h (* s 2.0) k (abs s)] (outputs :h h :k k))";
    let n = at(&w, OptLevel::O1, more, &Decisions::new());
    let p = ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!((w.value("main/h/mul", "gain"), p.changes()["create"], p.changes()["delete"]), (3.0, 2, 0));
    // The product no longer adds by itself.
    assert!(!w.object("main/h/mul").params.contains_key("chopop"));
}

#[test]
fn manual_values_move_with_their_field() {
    let body = "(let [h (- 1.0 x)] (outputs :h h))";
    let mut w = World::start(&build(&text(body), &o1()).graph, true);
    w.edit("main/h/sub", "postoff", 5.0);
    for _ in 0..2 {
        let n = at(&w, OptLevel::O1, body, &Decisions::new());
        assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty(), "turning a knob keeps the operator combined");
    }
    let n = at(&w, OptLevel::O0, body, &Decisions::new());
    let p = ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!(w.value("main/h/sub/const0", "const0value"), 5.0, "{:?}", p.operations);
    assert_eq!(w.base.overrides.get("main/h/sub/const0", "par.const0value").unwrap().value["value"], json!(5.0));
    assert!(!w.object("main/h/sub").params.contains_key("postoff") && !w.object("main/h/sub").params.contains_key("preop"));
    // An edit that nobody recorded yet moves as well.
    let mut w = World::start(&build(&text(body), &o1()).graph, true);
    w.edit("main/h/sub", "postoff", 6.0);
    let n = at(&w, OptLevel::O0, body, &Decisions::new());
    ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!(w.value("main/h/sub/const0", "const0value"), 6.0);
}

#[test]
fn settings_of_the_host_are_no_manual_edits() {
    let n = build(&text(PAIR), &Options::default());
    let mut w = World::start(&n.graph, true);
    assert_eq!(at(&w, OptLevel::O1, PAIR, &Decisions::new()).graph.nodes.len(), 3);
    // Without the record of their creation they could be anybody's, so the operators stay as they are.
    let known = std::mem::take(&mut w.base.factory);
    let b = at(&w, OptLevel::O1, PAIR, &Decisions::new());
    assert_eq!(b.graph.nodes, n.graph.nodes);
    assert!(why(&b, "fuse-operators").iter().any(|x| x.contains("changed by hand")));
    // Taking such a setting away is an edit too.
    w.base.factory = known;
    w.base.confirmed.get_mut("main/s/add").unwrap().remove("par.autoexportroot");
    assert_eq!(at(&w, OptLevel::O1, PAIR, &Decisions::new()).graph.nodes, n.graph.nodes);
}

#[test]
fn a_manual_wire_and_menu_move_with_the_combination() {
    let mut w = World::start(&build(&text(PAIR), &o1()).graph, true);
    // The combined operator adds x and y. By hand it now multiplies x by itself.
    let x = w.object("main/x").name.clone();
    let o = w.object("main/h/mul");
    o.inputs[1] = json!({"src": x, "out": 0});
    o.params.insert("chopop".into(), json!({"mode": "constant", "value": "mul"}));
    for level in [OptLevel::O1, OptLevel::O0] {
        let n = at(&w, level, PAIR, &Decisions::new());
        ok(w.sync(&n.graph, &Decisions::new()));
    }
    let o = w.object("main/s/add");
    assert_eq!((&o.inputs[1]["src"], &o.params["chopop"]["value"]), (&json!(x), &json!("mul")));
    let o = w.object("main/h/mul");
    assert!(o.inputs.iter().filter(|i| !i.is_null()).count() == 1 && !o.params.contains_key("chopop"));
}

#[test]
fn changing_the_level_is_a_reviewed_migration() {
    let (a, b) = both("(let [s (abs (- x y)) t (abs (- x y)) h (* s 2.0) k (+ t 1.0)] (outputs :h h :k k))");
    let body = "(let [s (abs (- x y)) t (abs (- x y)) h (* s 2.0) k (+ t 1.0)] (outputs :h h :k k))";
    let mut w = World::start(&a.graph, true);
    let none = Default::default();
    let n = at(&w, OptLevel::O1, body, &Decisions::new());
    let c = ok(tdl::client::plan_change(&n.graph, Some(&w.base), &w.live, &none, &Decisions::new(), &BTreeSet::new(), target()))
        .change
        .unwrap();
    assert!(c.plan.missing_approvals().iter().any(|x| *x == "optimizer:O1/2"), "{:?}", c.plan.approvals_required);
    assert!(c.plan.missing_approvals().iter().any(|x| x.starts_with("delete:")));
    assert!(c.plan.notes.iter().any(|x| x.contains("from O0") || x.contains("optimizer O0")));
    ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!(ids(&w.base.author), ids(&b.graph));
    // Back again, and nothing of the combined operators is left behind.
    let n = at(&w, OptLevel::O0, body, &Decisions::new());
    ok(w.sync(&n.graph, &Decisions::new()));
    assert_eq!(n.graph.nodes, a.graph.nodes);
    let ids = w.live.ids();
    for o in &w.live.objects {
        let want: BTreeSet<String> = a.graph.node(&ids[&o.name]).unwrap().params.keys().cloned().collect();
        let have: BTreeSet<String> = o.params.keys().filter(|k| *k != "autoexportroot").cloned().collect();
        assert_eq!(have, want, "{}", o.name);
    }
    // Neither does an empty network, where nothing can change its shape.
    let empty = World::start(&Graph { nodes: vec![], outputs: vec![], ..a.graph.clone() }, true);
    let c = ok(tdl::client::plan_change(&b.graph, Some(&empty.base), &empty.live, &none, &Decisions::new(), &BTreeSet::new(), target()));
    assert!(c.change.unwrap().plan.approvals_required.is_empty());
    // The same level needs no such approval.
    let c = ok(tdl::client::plan_change(&n.graph, Some(&w.base), &w.live, &none, &Decisions::new(), &BTreeSet::new(), target()))
        .change
        .unwrap();
    assert!(c.plan.operations.is_empty() && c.plan.approvals_required.is_empty());
}

#[test]
fn an_unrecorded_edit_of_a_vanishing_operator_is_a_conflict() {
    let mut w = World::start(&build(&text(PAIR), &Options::default()).graph, true);
    w.edit("main/s/add", "postoff", 1.0);
    let n = at(&w, OptLevel::O1, PAIR, &Decisions::new());
    let m = w.merge(&n.graph, &Decisions::new());
    let [c] = &m.conflicts[..] else { panic!("{:?}", m.conflicts) };
    assert_eq!(
        (c.reason.as_str(), c.address().as_str(), &c.choices[..]),
        ("delete_edit", "main/s/add", &[Choice::Source, Choice::Live][..])
    );
    let d = Decisions::from([(c.address(), Choice::Live)]);
    let n = at(&w, OptLevel::O1, PAIR, &d);
    ok(w.sync(&n.graph, &d));
    assert_eq!(w.value("main/s/add", "postoff"), 1.0);
    // The setting is not controlled by the program, and still keeps the operator.
    let n = at(&w, OptLevel::O1, PAIR, &Decisions::new());
    assert!(ok(w.sync(&n.graph, &Decisions::new())).operations.is_empty());
}

#[test]
fn a_generated_operator_drops_settings_it_no_longer_needs() {
    // Also at O0: `x + 1` becomes `x * 2`, and the old offset must not stay in the operator.
    for level in [OptLevel::O0, OptLevel::O1] {
        let o = Options { level, ..Default::default() };
        let mut w = World::start(&build(&text("(outputs :h (+ x 1.0))"), &o).graph, true);
        let id = w.base.author.nodes.last().unwrap().id.clone();
        let n = at(&w, level, "(outputs :h (* x 2.0))", &Decisions::new());
        ok(w.sync(&n.graph, &Decisions::new()));
        let id = if w.live.by_id(&id).is_some() { id } else { n.graph.outputs[0].1[0].src.clone() };
        assert_eq!(w.object(&id).params.keys().collect::<Vec<_>>(), ["autoexportroot", "gain"], "{level:?}");
    }
}

#[test]
fn write_back_works_on_combined_and_refuses_shared_operators() {
    let source = text("(let [h (* (abs x) 2.0)] (outputs :h h))");
    let now = build(&source, &o1());
    let read = |_: &str| Ok(source.clone());
    let value = json!({"mode": "constant", "value": 2.5});
    let e = ok(tdl::writeback::write_back(&now, "main/h/mul", "par.gain", &value, read, |_, t| Ok(build(t, &o1()))));
    assert_eq!((e.before.as_str(), e.after.as_str()), ("2.0", "2.5"));
    let source = text(TWINS);
    let read = |_: &str| Ok(source.clone());
    let e = tdl::writeback::write_back(&build(&source, &o1()), "main/a/mul", "par.gain", &value, read, |_, t| Ok(build(t, &o1())));
    assert_eq!(e.unwrap_err().code, "E521");
}

#[test]
fn an_imported_network_is_not_optimized() {
    let w = World::start(&build(&text(TWINS), &Options::default()).graph, true);
    let i = ok(tdl::import::import(&w.live, "t", "main", target()));
    let (a, b) = (build(&i.source, &Options::default()), build(&i.source, &o1()));
    assert_eq!(a.graph.nodes, b.graph.nodes);
}

// ---- generated histories

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

const NUMBERS: [&str; 6] = ["0.5", "2.0", "2.2", "-1.5", "0.3", "3.0"];

/// One value: operation, two operands by index, a literal.
#[derive(Clone, Copy, Debug)]
struct Line(usize, usize, usize, usize);

fn line(r: &mut Rng, lines: &[Line]) -> Line {
    // Equal values are what sharing is about, so many lines repeat another one.
    if !lines.is_empty() && r.next(3) == 0 {
        return lines[r.next(lines.len())];
    }
    let n = lines.len() + 2;
    Line(r.next(12), r.next(n), r.next(n), r.next(NUMBERS.len()))
}

fn start(r: &mut Rng) -> Vec<Line> {
    let mut lines = vec![];
    for _ in 0..2 + r.next(7) {
        lines.push(line(r, &lines));
    }
    lines
}

fn write(lines: &[Line], public: usize) -> String {
    let mut s = String::from("(let [");
    let name = |i: usize, k: usize| match if k < i + 2 { k } else { k % (i + 2) } {
        0 => "x".to_string(),
        1 => "y".to_string(),
        n => format!("v{}", n - 2),
    };
    for (i, Line(op, a, b, k)) in lines.iter().enumerate() {
        let (a, b, k) = (name(i, *a), name(i, *b), NUMBERS[*k]);
        let e = match op {
            0 | 1 => format!("(* {a} {k})"),
            2 | 3 => format!("(+ {a} {k})"),
            4 => format!("(- {k} {a})"),
            5 => format!("(abs {a})"),
            6 => format!("(- {a})"),
            7 => format!("(+ {a} {b})"),
            8 => format!("(- {a} {b})"),
            9 => format!("(* {a} {b})"),
            10 => format!("(max {a} {k})"),
            _ => format!("(lag {a} :key \"s{i}\" :attack (seconds 0.1) :release (seconds 0.2))"),
        };
        s += &format!("v{i} {e} ");
    }
    let last = lines.len() - 1;
    // Something reads the last values, so that few of them are dead.
    let back = |k: usize| last.saturating_sub(k);
    s += &format!("m1 (+ v{last} v{}) m2 (+ m1 v{}) m3 (+ m2 v{}) ", back(1), back(2), back(3));
    s + &format!(
        "t (td/constantTOP :id \"t\" :colorr v{} :colorg v{last})] (outputs :m m3 :p v{} :t t))",
        public % lines.len(),
        public / 7 % lines.len()
    )
}

/// The network as the host has it: the program with every setting that the operators really hold.
fn network(w: &World, g: &Graph) -> Graph {
    let mut g = w.base.overrides.apply(g);
    let ids = w.live.ids();
    for n in &mut g.nodes {
        let o = w.live.objects.iter().find(|o| ids[&o.name] == n.id).expect("confirmed");
        let have = w.live.fields(o, &ids, target());
        n.params.retain(|_, d| !matches!(d, Driver::Constant { .. }));
        for (k, v) in &have {
            if let Some(p) = k.strip_prefix("par.").filter(|_| v["mode"] == "constant") {
                n.params.insert(p.into(), Driver::from_logical(v));
            }
        }
    }
    g
}

#[derive(Default, Debug)]
struct Seen {
    edits: usize,
    kept: usize,
    ambiguous: usize,
    conflicts: usize,
    migrations: usize,
    combined: usize,
    shared: usize,
}

/// Edits of the source, edits of the network, changes of the level. The network must always compute what the reference
/// build computes with the same manual values, and no manual value may disappear without a decision.
fn history(seed: u64, seen: &mut Seen) -> Result<(), String> {
    let mut r = Rng(seed);
    let mut lines = start(&mut r);
    let (mut public, mut level) = (r.next(1000), if r.next(3) == 0 { OptLevel::O0 } else { OptLevel::O1 });
    let mut w = World::start(&build(&text(&write(&lines, public)), &Options { level, ..Default::default() }).graph, true);
    for step in 0..6 {
        match r.next(8) {
            0..=2 => {
                let i = r.next(lines.len());
                lines[i].3 = r.next(NUMBERS.len());
            }
            3 => {
                let i = r.next(lines.len());
                lines[i] = line(&mut r, &lines);
            }
            4 => lines.push(line(&mut r, &lines)),
            5 if lines.len() > 2 => {
                lines.pop();
            }
            6 => public = r.next(1000),
            _ => {
                level = if level == OptLevel::O0 { OptLevel::O1 } else { OptLevel::O0 };
                seen.migrations += 1;
            }
        }
        // At most one manual edit per step: a factor, an offset or a constant that the program controls.
        let mut manual = None;
        if r.next(2) == 0 {
            let fields: Vec<(String, String)> = (w.base.author.nodes.iter())
                .flat_map(|n| n.params.keys().map(|k| (n.id.clone(), k.clone())))
                .filter(|(_, k)| ["gain", "postoff", "const0value"].contains(&k.as_str()))
                .filter(|(id, _)| w.live.by_id(id).is_some())
                .collect();
            if !fields.is_empty() {
                let (id, k) = fields[r.next(fields.len())].clone();
                let v = 10.0 + r.next(100_000) as f64;
                w.edit(&id, &k, v);
                manual = Some((id, format!("par.{k}"), v));
                seen.edits += 1;
            }
        }
        let body = write(&lines, public);
        let place =
            manual.as_ref().map(|(id, k, _)| w.base.author.optimized.as_ref().map_or((id.clone(), k.clone()), |o| o.logical(id, k)));
        let (mut d, mut discarded) = (Decisions::new(), false);
        let n = loop {
            let n = at(&w, level, &body, &d);
            let m = w.merge(&n.graph, &d);
            if m.conflicts.is_empty() {
                break n;
            }
            for c in &m.conflicts {
                seen.conflicts += 1;
                seen.ambiguous += usize::from(c.code == "E521");
                if c.choices.is_empty() || d.len() > 20 || d.contains_key(&c.address()) {
                    return Err(format!("step {step}: no way out of {c:?}\n{body}"));
                }
                let pick = c.choices[r.next(c.choices.len())];
                discarded |= pick == Choice::Source;
                d.insert(c.address(), pick);
            }
        };
        w.sync(&n.graph, &d).map_err(|e| format!("step {step}: {e}\n{body}"))?;
        if let Some(o) = &n.graph.optimized {
            seen.combined += o.fused.len();
            seen.shared += o.shared.len();
        }
        let reference = build(&text(&body), &Options::default()).graph;
        let mut expected = w.base.overrides.clone();
        expected.fields.clear();
        for (id, f) in &w.base.overrides.fields {
            for (k, o) in f {
                let p = n.graph.optimized.as_ref().map_or((id.clone(), k.clone()), |x| x.logical(id, k));
                expected.set(&p.0, &p.1, o.value.clone(), o.pin);
            }
        }
        if let (Some((id, k, v)), Some(p), false) = (&manual, &place, discarded) {
            let now = expected.get(&p.0, &p.1).map(|o| o.value["value"].clone());
            let same = reference.node(&p.0).is_some_and(|x| reference.fields(x).get(&p.1).is_some_and(|y| y["value"].as_f64() == Some(*v)));
            // Without its old meaning in the new program, a kept value stays where it was made.
            let stayed = w.base.overrides.get(id, k).is_some_and(|o| o.value["value"].as_f64() == Some(*v));
            if now.as_ref().and_then(Value::as_f64) != Some(*v) && !same && !stayed {
                return Err(format!("step {step}: the edit {id}#{k} = {v} was lost ({now:?} at {p:?})\n{body}"));
            }
            seen.kept += 1;
        }
        let frames: Vec<(f32, f32)> =
            (0..12).map(|i| (SAMPLES[(i * 7 + step) % 15], SAMPLES[(i * 4 + 3) % 15])).chain([(0.137, 2.71), (1.9, -0.77)]).collect();
        same_network(&expected.apply(&reference), &network(&w, &n.graph), &frames)
            .map_err(|e| format!("step {step} at {level:?}: {e}\n{body}"))?;
    }
    Ok(())
}

fn campaign(seed: u64, n: u64) -> Seen {
    let mut seen = Seen::default();
    for i in 0..n {
        if let Err(e) = history(seed.wrapping_mul(1_000_003).wrapping_add(i), &mut seen) {
            panic!("history {i} of seed {seed}: {e}");
        }
    }
    seen
}

#[test]
fn edits_and_migrations_keep_the_meaning_of_the_network() {
    let s = campaign(33550, 150);
    assert!(s.combined > 50 && s.shared > 10 && s.ambiguous > 0 && s.kept > 50, "{s:?}");
}

#[test]
#[ignore = "extended run: cargo test --release --test sharing -- --ignored"]
fn extended_histories() {
    let get = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (seed, n) = (get("TDL_SEED", 33550), get("TDL_PROGRAMS", 10_000));
    println!("{n} histories, seed {seed}: {:?}", campaign(seed, n));
}

/// The logical simulator knows nothing about operators, so it checks the model of the native graph.
#[test]
fn the_native_model_agrees_with_the_logical_one() {
    let mut r = Rng(7);
    for _ in 0..200 {
        let lines = start(&mut r);
        let n = build(&text(&write(&lines, r.next(1000))), &o1());
        let (mut s, mut t) = (ok(Sim::new(&n.logical.program, target())), NativeSim::new(&n.graph, target()));
        for (x, y) in [(0.3, -1.7), (2.5, 0.1), (-0.0, 9.0)] {
            let f = ok(s.step(&BTreeMap::from([("x".into(), Lit::F32(x)), ("y".into(), Lit::F32(y))]), None, 1.0 / 60.0));
            let g = t.step(&BTreeMap::from([("main/x".into(), x), ("main/y".into(), y)]), 1.0 / 60.0);
            for (k, wires) in n.graph.outputs.iter().filter(|o| o.0 != "t") {
                assert!(equal(f.output(k).unwrap(), &g[&wires[0].src]), "{k}: {:?} {:?}", f.output(k), g[&wires[0].src]);
            }
        }
    }
}

/// Sizes of representative programs. The table of docs/OPTIMIZER.md; times are printed by the ignored benchmark.
fn workloads() -> Vec<(&'static str, String, &'static str)> {
    let bank = "(module bank)
(defn stage [[v (Signal F32)] [gain F32]] (Signal F32) (max 0.0 (- 1.0 (* (abs v) gain))))
(defpatch main [[x (Signal F32)] [y (Signal F32)]]
  (let [rows (for [i (range 16) :key i]
          (let [d (abs (- x y)) h (* (stage d 2.0) (f32 (+ i 1))) k (stage d (f32 (+ i 1)))] (td/boxSOP :id \"b\" :sizey h :sizex k)))]
    (outputs :rows (separate-ports rows))))";
    let example = |f: &str| read(&format!("examples/{f}.tdl"));
    vec![
        ("stage", example("stage"), "main"),
        ("cube", example("cube"), "main"),
        ("wall", example("wall"), "wall"),
        ("audio-visual", example("audio-visual/src/main"), "main"),
        ("meters", example("meters"), "meters"),
        ("bank of 16", bank.into(), "main"),
    ]
}

fn compile_workload(text: &str, patch: &str, o: &Options) -> Option<Native> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::<String, String>::new());
    let job = Job { file: "w.tdl", text, sources: &libs, patch, target: target(), budget: Budget::default(), strict: false };
    Some(ok(job.native_with(&Policy { level: Level::Open, rules: vec![], assets: &assets }, ROOT, o)))
        .filter(|n| n.graph.blockers.is_empty())
}

fn links(g: &Graph) -> usize {
    g.nodes.iter().map(|n| n.inputs.iter().flatten().count() + n.params.values().map(|d| d.sources().len()).sum::<usize>()).sum()
}

#[test]
fn measured_operators_and_links() {
    let mut seen = vec![];
    for (name, text, patch) in workloads() {
        let (Some(a), Some(b)) = (compile_workload(&text, patch, &Options::default()), compile_workload(&text, patch, &o1())) else {
            seen.push((name, 0, 0, 0, 0, 0, 0));
            continue;
        };
        let r = report(&b);
        assert_eq!((r.before.operators, r.after.operators), (Some(a.graph.nodes.len()), Some(b.graph.nodes.len())));
        let fused = count(&b, "fuse-operators") + count(&b, "negate-and-offset");
        seen.push((
            name,
            a.graph.nodes.len(),
            b.graph.nodes.len(),
            links(&a.graph),
            links(&b.graph),
            fused,
            count(&b, "common-subexpression"),
        ));
    }
    // The table of docs/OPTIMIZER.md: operators, links, combined, shared. The wall has no native form yet.
    let want = [
        ("stage", 3, 3, 2, 2, 0, 0),
        ("cube", 9, 9, 10, 10, 0, 0),
        ("wall", 0, 0, 0, 0, 0, 0),
        ("audio-visual", 5, 5, 4, 4, 0, 0),
        ("meters", 58, 20, 72, 34, 23, 14),
        ("bank of 16", 258, 117, 288, 132, 48, 59),
    ];
    assert_eq!(seen, want);
}

#[test]
#[ignore = "prints times: cargo test --release --test sharing benchmark -- --ignored --nocapture"]
fn benchmark() {
    println!("| Program | Build at O0, ms | Build at O1, ms | of that the optimizer, ms |");
    for (name, text, patch) in workloads() {
        let mut t = [vec![], vec![], vec![]];
        for _ in 0..50 {
            let s = std::time::Instant::now();
            compile_workload(&text, patch, &Options::default());
            t[0].push(s.elapsed().as_secs_f64() * 1e3);
            let s = std::time::Instant::now();
            let n = compile_workload(&text, patch, &o1());
            t[1].push(s.elapsed().as_secs_f64() * 1e3);
            t[2].push(n.map_or(0.0, |n| report(&n).elapsed.as_secs_f64() * 1e3));
        }
        let m = t.map(|mut v| {
            v.sort_by(f64::total_cmp);
            v[25]
        });
        println!("| {name} | {:.2} | {:.2} | {:.2} |", m[0], m[1], m[2]);
    }
}
