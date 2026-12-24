//! O1 against the reference O0: same values, same state, same operators written by the author, same meaning of edits.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::compiler::{Job, Native};
use tdl::diag::Res;
use tdl::expand::Budget;
use tdl::ir::{Program, Rhs};
use tdl::lower::{Level, Policy};
use tdl::optimizer::{OptLevel, Options, Report, optimize};
use tdl::scalar::Lit;
use tdl::sim::{Sim, Val};
use tdl::sync::Choice;

fn build_with(text: &str, o: &Options, level: Level) -> Res<Native> {
    let libs = BTreeMap::new();
    let assets = BTreeMap::from([("s.pyexpr".to_string(), "me.time.seconds".to_string())]);
    let job = Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict: false };
    job.native_with(&Policy { level, rules: vec![], assets: &assets }, ROOT, o)
}

fn o1(protected: &[&str]) -> Options {
    Options { level: OptLevel::O1, protected: protected.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

fn build(text: &str, o: &Options) -> Native {
    ok(build_with(text, o, Level::Open))
}

/// Both levels of a patch with the scalar inputs `x` and `y`.
fn both(body: &str) -> (Native, Native) {
    let text = format!("(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n  {body})");
    (build(&text, &Options::default()), build(&text, &o1(&[])))
}

fn report(n: &Native) -> &Report {
    n.logical.optimization.as_ref().expect("O1 has a report")
}

fn rules(n: &Native) -> BTreeSet<&str> {
    report(n).applied.iter().map(|a| a.rule).collect()
}

fn paths(p: &Program) -> BTreeSet<String> {
    p.bindings.iter().map(|b| b.path.clone()).collect()
}

fn equal(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Lit(Lit::F32(x)), Val::Lit(Lit::F32(y))) => x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan(),
        (Val::Lit(Lit::F64(x)), Val::Lit(Lit::F64(y))) => x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan(),
        (Val::Many(x), Val::Many(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| equal(&Val::Lit(x.clone()), &Val::Lit(y.clone())))
        }
        _ => a == b,
    }
}

const SAMPLES: [f32; 12] = [0.0, -0.0, 1.0, -1.0, 0.1, -2.5, 1e-45, f32::MAX, f32::MIN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

/// Runs both programs on the same inputs. Outputs, state and every value that both still have must agree bit for bit.
fn agree(a: &Program, b: &Program, frames: &[(f32, f32)]) -> Result<(), String> {
    let (mut s, mut t) = (ok(Sim::new(a, target())), ok(Sim::new(b, target())));
    for (i, (x, y)) in frames.iter().enumerate() {
        let inputs = BTreeMap::from([("x".to_string(), Lit::F32(*x)), ("y".to_string(), Lit::F32(*y))]);
        let (f, g) = (ok(s.step(&inputs, None, 1.0 / 60.0)), ok(t.step(&inputs, None, 1.0 / 60.0)));
        if f.outputs.len() != g.outputs.len() || f.unsupported != g.unsupported {
            return Err(format!("frame {i}: {:?} / {:?}", f.unsupported, g.unsupported));
        }
        for ((k, v), (l, w)) in f.outputs.iter().zip(&g.outputs) {
            if k != l || !equal(v, w) {
                return Err(format!("frame {i}, x={x} y={y}: output {k} = {v:?}, optimized {l} = {w:?}"));
            }
        }
        for (k, w) in &g.values {
            if f.values.get(k).is_some_and(|v| !equal(v, w)) {
                return Err(format!("frame {i}, x={x} y={y}: {k} = {:?}, optimized {w:?}", f.values[k]));
            }
        }
        let (m, n) = (s.export(), t.export());
        if m.len() != n.len() || m.iter().zip(&n).any(|((k, v), (l, w))| k != l || v.kind != w.kind || !equal(&v.value, &w.value)) {
            return Err(format!("frame {i}: state {m:?}, optimized {n:?}"));
        }
    }
    Ok(())
}

fn samples() -> Vec<(f32, f32)> {
    SAMPLES.iter().flat_map(|x| SAMPLES.iter().map(|y| (*x, *y))).collect()
}

#[test]
fn every_rule_fires_and_keeps_every_value() {
    // The result is read by an operator of its own, so nothing but the rule decides.
    let cases = [
        ("(* x 1.0)", "neutral-operand"),
        ("(* 1.0 x)", "neutral-operand"),
        ("(/ x 1.0)", "neutral-operand"),
        ("(- x 0.0)", "neutral-operand"),
        ("(+ x -0.0)", "neutral-operand"),
        ("(+ -0.0 x)", "neutral-operand"),
        ("(min x x)", "same-operands"),
        ("(max x x)", "same-operands"),
        ("(- (- x))", "involution"),
        ("(abs (- x))", "sign-ignored"),
        ("(abs (abs x))", "idempotent"),
        ("(floor (floor x))", "idempotent"),
        ("(clamp (clamp x 0.0 1.0) 0.0 1.0)", "idempotent"),
        ("(clamp (clamp x 0.2 0.5) 0.0 1.0)", "idempotent"),
        ("(f32 x)", "redundant-conversion"),
        ("(f32 (f64 x))", "redundant-conversion"),
        ("(select true x y)", "static-branch"),
        ("(select false x (* y 3.0))", "static-branch"),
        ("(select (< y 0.5) x x)", "same-branches"),
        ("(select (and (< x y) true) x y)", "neutral-operand"),
        ("(select (or false (< x y)) x y)", "neutral-operand"),
        ("(select (and (< x y) false) x y)", "absorbing-operand"),
        ("(select (or true (< x y)) x y)", "absorbing-operand"),
        ("(select (not (not (< x y))) x y)", "involution"),
        ("(+ x (iterate [a 1.0] :max 5 (* a 2.0)))", "fold-loop"),
        ("(+ x (select true 2.0 y))", "static-branch"),
        ("(+ x (* 3.0 (iterate [a 1.0] :max 3 (+ a 0.1))))", "fold-constant"),
        ("(iterate [a x] :max 4 :while false (* a y))", "static-branch"),
    ];
    for (e, rule) in cases {
        let (a, b) = both(&format!("(let [r {e} s (+ r 0.25)] (outputs :s s))"));
        assert!(rules(&b).contains(rule), "{e}: {:?}\nskipped {:?}", report(&b).applied, report(&b).skipped);
        assert!(b.logical.program.bindings.len() < a.logical.program.bindings.len(), "{e} leaves everything in place");
        agree(&a.logical.program, &b.logical.program, &samples()).unwrap_or_else(|m| panic!("{e}: {m}"));
        assert!(report(&b).converged);
    }
}

#[test]
fn unsound_or_inexact_rewrites_do_not_happen() {
    for e in [
        "(+ x 0.0)",
        "(+ 0.0 x)",
        "(- x -0.0)",
        "(- 0.0 x)",
        "(* x 0.0)",
        "(* x -1.0)",
        "(- x x)",
        "(/ x x)",
        "(/ 1.0 x)",
        "(* (* x 0.1) 10.0)",
        "(+ (+ x 0.1) 0.2)",
        "(clamp (clamp x 0.0 1.0) 0.2 0.5)",
        "(min (max x y) x)",
        "(sqrt (* x x))",
        "(f32 (int (floor (clamp x 0.0 9.0))))",
    ] {
        let (a, b) = both(&format!("(outputs :s (+ {e} 0.25))"));
        assert_eq!(a.logical.program.canonical(), b.logical.program.canonical(), "{e}: {:?}", report(&b).applied);
    }
    // The reason is reported where the rule looks tempting.
    let (_, b) = both("(outputs :s (* 2.0 (+ x 0.0)))");
    assert!(report(&b).skipped.iter().any(|s| s.reason.contains("-0.0")), "{:?}", report(&b).skipped);
}

#[test]
fn dead_code_goes_only_when_it_is_pure_and_computed() {
    let (a, b) = both(
        "(let [unused (* (+ x 3.0) y) kept (lag x :key \"env\" :attack (seconds 0.1) :release (seconds 0.1))
               op (td/noiseCHOP :id \"loose\") driven (td/constantCHOP :id \"m\" :const0value (* y 2.0))]
           (outputs :s (* x 2.0)))",
    );
    let gone: Vec<&str> = report(&b).eliminated.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(gone, ["main/unused/add", "main/unused/mul"]);
    // An unconnected operator, a lag nobody reads and the driver of an unconnected operator all stay.
    for id in ["main/loose", "main/env", "main/m", "main/driven/mul"] {
        let here = |n: &Native| paths(&n.logical.program).iter().any(|p| p == id);
        assert!(!here(&a) || here(&b), "{id} is gone");
    }
    let why = |id: &str| report(&b).skipped.iter().find(|s| s.id == id).map(|s| s.reason.clone()).unwrap_or_default();
    assert!(why("main/loose").contains("written in the program"), "{:?}", report(&b).skipped);
    assert!(why("main/env").contains("state cell"));
    let ids: BTreeSet<_> = b.graph.nodes.iter().map(|n| n.id.clone()).collect();
    assert_eq!(a.graph.nodes.iter().filter(|n| !ids.contains(&n.id)).count(), 2);
}

#[test]
fn operands_with_state_operators_or_failures_are_not_dropped() {
    let lag = "(lag y :key \"env\" :attack (seconds 0.1) :release (seconds 0.1))";
    for hidden in [
        lag.to_string(),
        "(channel (td/noiseCHOP :id \"n\") 0)".into(),
        "(channel (external \"other\" CHOP) 0)".into(),
        // `int` fails for large values, and integers can overflow.
        "(f32 (int y))".into(),
    ] {
        let text = format!("(let [h {hidden}] (outputs :s (+ 0.5 (select true x h))))");
        let (a, b) = both(&text);
        assert!(!rules(&b).contains("static-branch"), "{hidden}: {:?}", report(&b).applied);
        assert!(report(&b).skipped.iter().any(|s| s.rule == "static-branch" && s.reason.contains("may lie behind")), "{hidden}");
        assert_eq!(paths(&a.logical.program), paths(&b.logical.program));
    }
}

#[test]
fn values_with_an_operator_that_must_stay_keep_all_their_readers() {
    // Output, wire, reference, expression read and `:after` name the operator, not only its value.
    let (_, b) = both("(let [p (* x 1.0)] (outputs :p p :q (* p 2.0)))");
    assert!(report(&b).applied.is_empty(), "{:?}", report(&b).applied);
    assert!(report(&b).skipped.iter().any(|s| s.id == "main/p/mul" && s.reason.contains("output of the patch")));
    assert_eq!(b.graph.node("main/q/mul").unwrap().inputs[0].as_ref().unwrap().src, "main/p/mul");
    // A computed constant that is an output becomes one constant operator with the old id. Readers stay with it.
    let (_, b) = both("(let [c (iterate [a 1.0] :max 3 (* a 2.0))] (outputs :c c :q (* x c)))");
    let c = b.logical.program.bindings.iter().find(|b| matches!(b.rhs, Rhs::Const(_))).expect("constant in place");
    assert_eq!(b.graph.node(&c.path).unwrap().params["const0value"].logical().unwrap()["value"], json!(8.0));
    assert_eq!(b.graph.node("main/q/mul").unwrap().inputs.iter().flatten().count(), 2);
}

#[test]
fn a_driven_parameter_stays_driven() {
    let text = "(let [k (* x 1.0) c (select true 2.0 y) m (td/constantTOP :id \"m\" :colorr k :colorg c)] (outputs :m m))";
    let (a, b) = both(text);
    let driver = |n: &Native, k: &str| n.graph.node("main/m").unwrap().params[k].clone();
    // The source moves to the equal signal; the mode does not change.
    assert_eq!(driver(&a, "colorr").sources(), ["main/k/mul"]);
    assert_eq!(driver(&b, "colorr").sources(), ["main/x"]);
    assert_eq!(std::mem::discriminant(&driver(&a, "colorr")), std::mem::discriminant(&driver(&b, "colorr")));
    // A known value does not turn the signal into a constant parameter.
    assert_eq!(driver(&b, "colorg").sources(), ["main/c/select"]);
    assert_eq!(b.graph.node("main/c/select").unwrap().class, "constantCHOP");
}

#[test]
fn feedback_and_state_survive() {
    let text = "(module t)\n(defpatch main [[frame TOP] [x (Signal F32)]]
      (state history TOP :init (black-like (cross frame frame :amount 0.5)) :clock :frame :key \"echo\")
      (let [image (cross frame (prev history) :amount (* x 1.0))] (next history image) (outputs :image image)))";
    let (a, b) = (build(text, &Options::default()), build(text, &o1(&[])));
    let states = |n: &Native| n.graph.nodes.iter().filter_map(|n| n.state_id.clone()).collect::<Vec<_>>();
    assert_eq!(states(&a), states(&b));
    assert_eq!(a.logical.program.canonical()["states"], b.logical.program.canonical()["states"]);
    let feedback = |n: &Native| n.graph.nodes.iter().find(|n| n.class == "feedbackTOP").unwrap().clone();
    assert_eq!(feedback(&a).params, feedback(&b).params);
    // The picture that gives the shape of the first frame stays: a feedback operator without a wire is an error in TouchDesigner.
    let gone: Vec<_> = report(&b).eliminated.iter().filter(|e| e.kind == "operator").map(|e| e.id.clone()).collect();
    assert!(gone.is_empty(), "{:?}", report(&b).eliminated);
    for n in [&a, &b] {
        let start = feedback(n).inputs[0].clone().expect("the size comes over a wire");
        let black = n.graph.node(&start.src).expect("listed");
        let like = &black.inputs[0].as_ref().expect("an image of the same size").src;
        assert_eq!((black.class.as_str(), n.graph.node(like).unwrap().class.as_str()), ("levelTOP", "crossTOP"));
    }
    assert_eq!((report(&b).before.operators, report(&b).after.operators), (Some(a.graph.nodes.len()), Some(b.graph.nodes.len())));
}

#[test]
fn scalar_feedback_with_a_neutral_step_keeps_its_transition() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]
      (state s (Signal F32) :init 0.0 :clock :frame :key \"sum\")
      (let [z (+ (* (prev s) 1.0) x)] (next s z) (outputs :z z)))";
    let r = [Options::default(), o1(&[])].map(|o| build_with(text, &o, Level::Open).map(|n| n.logical));
    let [a, b] = r.map(|r| ok(r).program);
    assert!(b.bindings.len() < a.bindings.len());
    agree(&a, &b, &samples()).unwrap();
}

#[test]
fn a_state_that_nobody_reads_keeps_its_next_value() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]
      (state s (Signal F32) :init 0.0 :clock :frame :key \"sum\")
      (let [z (* x 3.0)] (next s z) (outputs :o (* y 2.0))))";
    let [a, b] = [Options::default(), o1(&[])].map(|o| build(text, &o).logical.program);
    assert_eq!(a.canonical(), b.canonical());
}

#[test]
fn an_operand_with_other_readers_is_not_bypassed() {
    // An edit of the shared operator reaches both readers at O0, so it has to at O1.
    let (_, b) = both("(let [n (- x) a (abs n) c (* n 2.0)] (outputs :a a :c c))");
    assert!(report(&b).applied.is_empty(), "{:?}", report(&b).applied);
    assert_eq!(b.graph.node("main/a/abs").unwrap().inputs[0].as_ref().unwrap().src, "main/n/neg");
    let (_, b) = both("(let [n (- x) a (- n) c (* n 2.0) d (+ a 1.0)] (outputs :d d :c c))");
    // The second sign has one reader and joins the sum. The first one stays for both.
    assert_eq!(rules(&b), BTreeSet::from(["fuse-operators"]), "{:?}", report(&b).applied);
    assert_eq!(b.graph.node("main/d/add").unwrap().inputs[0].as_ref().unwrap().src, "main/n/neg");
}

#[test]
fn instantaneous_cycles_are_still_errors() {
    let text = "(module t)\n(defpatch main []
      (rec [[a CHOP] (td/mathCHOP :id \"a\" :inputs [b]) [b CHOP] (td/mathCHOP :id \"b\" :inputs [a])] (outputs :a a)))";
    for o in [Options::default(), o1(&[])] {
        assert_eq!(code(build_with(text, &o, Level::Open)), "E410");
    }
}

#[test]
fn foreign_and_external_parts_are_untouched() {
    let (a, b) = both(
        "(let [e (external \"cam\" CHOP)
               m (td/mathCHOP :id \"m\" :inputs [e] :gain (py-expr F32 :source (asset \"s.pyexpr\") :reads [] :reason \"clock\"))
               n (td/mathCHOP :id \"n\" :inputs [m] :gain (td-expr F32 :reads {:k (ref m)} :body (* 1.0 (channel :k 0))))]
           (outputs :n n :v (channel e 0)))",
    );
    assert_eq!(a.logical.program.canonical(), b.logical.program.canonical());
    assert_eq!((a.graph.nodes, a.graph.outputs), (b.graph.nodes.clone(), b.graph.outputs.clone()));
    assert!(report(&b).applied.is_empty());
}

#[test]
fn o0_is_the_reference_and_o1_is_deterministic_and_idempotent() {
    let body = "(let [a (* x 1.0) b (+ (select true a y) (iterate [k 1.0] :max 4 (* k 1.5))) unused (* y 9.0)] (outputs :s (* b 2.0)))";
    let text = format!("(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n  {body})");
    let libs = BTreeMap::new();
    let none = BTreeMap::new();
    let job =
        Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict: false };
    let policy = Policy { level: Level::Open, rules: vec![], assets: &none };
    let (plain, zero) = (ok(job.native(&policy, ROOT)), build(&text, &Options::default()));
    assert_eq!((&plain.graph, &plain.origins), (&zero.graph, &zero.origins));
    assert!(zero.logical.optimization.is_none());
    let (one, two) = (build(&text, &o1(&[])), build(&text, &o1(&[])));
    assert_eq!((&one.graph, &one.origins), (&two.graph, &two.origins));
    assert_eq!(json!(report(&one)), json!(report(&two)));
    let mut again = one.logical.program.clone();
    let r = ok(optimize(&mut again, target(), &o1(&[])));
    assert!(r.applied.is_empty() && r.eliminated.is_empty(), "{:?}", r.applied);
    assert_eq!(again.canonical(), one.logical.program.canonical());
}

#[test]
fn removed_values_can_be_traced() {
    let (a, b) = both("(let [g (* x 1.0) h (* (- g 0.0) 1.0) m (td/constantCHOP :id \"m\" :const0value h)] (outputs :m m))");
    assert!(b.graph.nodes.len() + 3 == a.graph.nodes.len());
    for id in ["main/g/mul", "main/h/mul", "main/h/sub"] {
        assert!(
            b.origins.eliminated.iter().any(|e| e.0 == id && e.1.starts_with("neutral-operand: readers use main/")),
            "{:?}",
            b.origins.eliminated
        );
        // The chain ends at the operator that really carries the value.
        let o = b.origins.find(id, None);
        assert!(o.iter().any(|o| o.physical == "main/x" && o.passes == ["optimize.neutral-operand"]), "{id}: {o:?}");
    }
}

#[test]
fn a_blocked_graph_is_not_trimmed() {
    // `sqrt` has no lowering, so its operand has no reader among the operators that could be built.
    let (a, b) = both("(outputs :s (sqrt (* x 2.0)))");
    assert_eq!((a.graph.blockers.len(), b.graph.blockers.len()), (1, 1));
    assert_eq!(a.graph.nodes, b.graph.nodes);
}

// ---- manual edits

const STAGE: &str = "(module t)\n(defpatch main [[x (Signal F32)]]
  (let [a (* x %K) b (+ a 0.5) m (td/constantCHOP :id \"m\" :const0value b)] (outputs :m m)))";

fn stage(k: &str) -> String {
    STAGE.replace("%K", k)
}

#[test]
fn an_override_keeps_its_operator_and_all_readers() {
    let id = "main/a/mul";
    let mut w = World::new(&build(&stage("2.0"), &o1(&[])).graph);
    w.edit(id, "gain", 3.0);
    // The program now says 1.0. Without the override the operator would be redundant.
    let free = build(&stage("1.0"), &o1(&[]));
    assert!(free.graph.node(id).is_none());
    let m = w.merge(&free.graph, &Default::default());
    assert_eq!((m.conflicts.len(), m.conflicts[0].reason.as_str(), m.deletes.len()), (1, "delete_edit", 0));
    // Recorded as an override, it protects the operator, and the usual conflict about the value remains.
    ok(w.sync(&build(&stage("2.0"), &o1(&[])).graph, &Default::default()));
    let held = build(&stage("1.0"), &o1(&[id]));
    assert_eq!(held.graph.node("main/b/add").unwrap().inputs[0].as_ref().unwrap().src, id);
    assert!(report(&held).skipped.iter().any(|s| s.id == id && s.reason.contains("manual override")));
    let m = w.merge(&held.graph, &Default::default());
    assert_eq!(m.conflicts[0].reason, "source_masked");
    ok(w.sync(&held.graph, &BTreeMap::from([(m.conflicts[0].address(), Choice::Live)])));
    assert_eq!(w.value(id, "gain"), 3.0);
}

#[test]
fn an_overridden_operand_is_not_looked_through() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)]]
      (let [a (clamp x 0.0 1.0) b (clamp a 0.0 1.0) m (td/constantCHOP :id \"m\" :const0value b)] (outputs :m m)))";
    assert!(build(text, &o1(&[])).graph.node("main/b/clamp").is_none());
    // Somebody raised the inner limit by hand, so the outer one matters again.
    assert!(build(text, &o1(&["main/a/clamp"])).graph.node("main/b/clamp").is_some());
    // The same for a constant that lowering made for an operand.
    let text = "(module t)\n(defpatch main [[x (Signal F32)]]
      (let [unused (- 2.0 x) m (td/constantCHOP :id \"m\" :const0value x)] (outputs :m m)))";
    assert!(build(text, &o1(&[])).graph.node("main/unused/sub/const0").is_none());
    assert!(build(text, &o1(&["main/unused/sub/const0"])).graph.node("main/unused/sub/const0").is_some());
}

#[test]
fn removal_from_a_live_network_needs_an_approval() {
    let mut w = World::new(&build(&stage("1.0"), &Options::default()).graph);
    let g = build(&stage("1.0"), &o1(&[])).graph;
    let m = w.merge(&g, &Default::default());
    assert_eq!(m.deletes, BTreeSet::from(["main/a/mul".to_string()]));
    let none = BTreeSet::new();
    let p = ok(tdl::plan::build(&tdl::plan::Request {
        graph: &m.graph,
        live: &w.live,
        target: target(),
        deletes: &m.deletes,
        approvals: &none,
    }));
    assert!(p.missing_approvals().iter().any(|a| a.contains("main/a/mul")), "{:?}", p.missing_approvals());
    ok(w.sync(&g, &Default::default()));
}

#[test]
fn write_back_refuses_a_literal_that_would_remove_its_operator_or_that_is_shared() {
    let back = |now: &Native, value: f64, text: &str| {
        tdl::writeback::write_back(
            now,
            "main/a/mul",
            "par.gain",
            &json!({"mode": "constant", "value": value}),
            |_| Ok(text.to_string()),
            |_, t| build_with(t, &o1(&[]), Level::Open),
        )
    };
    let text = stage("2.0");
    let now = build(&text, &o1(&["main/a/mul"]));
    assert!(ok(back(&now, 2.5, &text)).text.contains("(* x 2.5)"));
    assert_eq!(code(back(&now, 1.0, &text)), "E510");
    // One literal in a function used twice. At O1 only one instance is left, but the literal still means both.
    let shared = "(module t)\n(defn f [[v (Signal F32)]] (Signal F32) (* v 2.0))
(defpatch main [[x (Signal F32)] [y (Signal F32)]]
  (let [a (f x) unused (f y) m (td/constantCHOP :id \"m\" :const0value a)] (outputs :m m)))";
    let now = build(shared, &o1(&[]));
    assert_eq!(now.graph.nodes.iter().filter(|n| n.id.ends_with("/mul")).count(), 1);
    assert!(now.origins.entries.iter().all(|e| e.field.as_deref() != Some("par.gain") || e.physical == "main/m" || e.inverse.is_none()));
    assert_eq!(code(back(&now, 2.5, shared)), "E510");
}

// ---- generated programs

const NUMBERS: [&str; 8] = ["0.0", "-0.0", "1.0", "-1.0", "0.5", "2.0", "0.1", "3.0"];

/// A well-typed patch from a list of numbers. Shorter lists give smaller patches, so failures shrink well.
fn program(code: &[u32], drive: bool) -> String {
    let mut lines = String::new();
    let mut last = 1usize;
    for (i, c) in code.iter().enumerate() {
        let mut c = *c as usize;
        let mut pick = |n: usize| {
            let r = c % n;
            c /= n;
            r
        };
        let kind = pick(18);
        let var = |k: usize| match k % (i + 2) {
            0 => "x".to_string(),
            1 => "y".to_string(),
            k => format!("v{}", k - 2),
        };
        // Recent values are more likely, which makes chains.
        let recent = |k: usize| var((i + 1).saturating_sub(k));
        let (a, b, l) = (recent(pick(3)), var(pick(64)), NUMBERS[pick(8)]);
        let op = ["+", "-", "*"][pick(3)];
        let e = match kind {
            0 | 1 => format!("({op} {a} {l})"),
            2 => format!("({op} {l} {a})"),
            3 => format!("({op} {a} {b})"),
            4 => format!("(/ {a} {})", ["1.0", "2.0", "-1.0"][pick(3)]),
            5 => format!("(- {a})"),
            6 => format!("(abs {a})"),
            7 => format!("(floor {a})"),
            8 => format!("({} {a} {b})", ["min", "max"][pick(2)]),
            9 => format!("(clamp {a} {})", ["0.0 1.0", "-1.0 2.0", "0.2 0.5"][pick(3)]),
            10 => format!("(f32 (f64 {a}))"),
            11 => format!("(select {} {a} {b})", ["true", "false"][pick(2)]),
            12 => format!("(select (< {a} {b}) {b} {a})"),
            13 => format!("(select (and (< {a} {l}) {}) {a} {l})", ["true", "false"][pick(2)]),
            14 => format!("(lag {a} :key \"k{i}\" :attack (seconds 0.1) :release (seconds 0.0))"),
            15 => format!("(iterate [n {l}] :max {} (+ (* n 0.5) 1.0))", 1 + pick(6)),
            16 => format!("(iterate [n {a}] :max 3 :while (< n {l}) (+ n 1.0))"),
            _ => format!("(+ {a} (select true {l} {b}))"),
        };
        lines += &format!("        v{i} {e}\n");
        last = i;
    }
    let extra = if drive { format!("        op (td/constantCHOP :id \"op\" :const0value v{last})\n") } else { String::new() };
    let mid = last / 2;
    format!(
        "(module t)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n  (let [v (* x 0.5)\n{lines}{extra}  ]\n    (outputs :last v{last} :mid (* v{mid} 0.5))))"
    )
}

fn check(code: &[u32], drive: bool, frames: &[(f32, f32)]) -> Result<Option<(usize, usize)>, String> {
    let text = program(code, drive);
    let libs = BTreeMap::new();
    let job =
        Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict: false };
    // Static operands may violate a contract, for example a clamp of a literal. That is not a case for the optimizer.
    let Ok(a) = job.logical() else { return Ok(None) };
    let b = job.logical_with(&o1(&[])).map_err(|d| format!("{d}\n{text}"))?;
    let r = b.optimization.as_ref().unwrap();
    if !r.converged {
        return Err(format!("no fixed point\n{text}"));
    }
    agree(&a.program, &b.program, frames).map_err(|m| format!("{m}\n{text}\n{}\n{}", a.program.listing(), b.program.listing()))?;
    let mut again = b.program.clone();
    let r2 = ok(optimize(&mut again, target(), &o1(&[])));
    if !r2.applied.is_empty() || again.canonical() != b.program.canonical() {
        return Err(format!("not idempotent: {:?}\n{text}", r2.applied));
    }
    let assets = BTreeMap::new();
    let policy = Policy { level: Level::Open, rules: vec![], assets: &assets };
    let n = job.native_with(&policy, ROOT, &o1(&[])).map_err(|d| format!("{d}\n{text}"))?;
    let base = job.native(&policy, ROOT).map_err(|d| format!("{d}\n{text}"))?;
    let known: BTreeSet<&String> = base.graph.nodes.iter().map(|n| &n.id).chain(base.origins.eliminated.iter().map(|e| &e.0)).collect();
    if let Some(x) = n.graph.nodes.iter().find(|x| !known.contains(&x.id) && !x.id.contains("/const")) {
        return Err(format!("new operator {}\n{text}", x.id));
    }
    let blocked = |n: &Native| n.graph.blockers.len();
    if blocked(&n) > blocked(&base) {
        return Err(format!("the optimizer made lowering harder: {:?}\n{text}", n.graph.blockers));
    }
    Ok(Some((a.program.bindings.len(), b.program.bindings.len())))
}

fn frame() -> impl Strategy<Value = (f32, f32)> {
    let v = || prop_oneof![2 => proptest::sample::select(&SAMPLES[..]), 1 => any::<f32>(), 2 => -4.0f32..4.0];
    (v(), v())
}

#[test]
fn generated_programs_behave_the_same() {
    let config = ProptestConfig {
        cases: 400,
        failure_persistence: None,
        rng_seed: proptest::test_runner::RngSeed::Fixed(33550),
        ..ProptestConfig::default()
    };
    let input = (proptest::collection::vec(any::<u32>(), 1..24), any::<bool>(), proptest::collection::vec(frame(), 1..8));
    let run =
        |(code, drive, frames): (Vec<u32>, bool, Vec<(f32, f32)>)| check(&code, drive, &frames).map(|_| ()).map_err(TestCaseError::fail);
    if let Err(e) = proptest::test_runner::TestRunner::new(config).run(&input, run) {
        panic!("{e}");
    }
}

/// Reproducible long run: `cargo test --release --test optimizer -- --ignored`.
#[test]
#[ignore = "extended run"]
fn extended_differential_run() {
    let n: u64 = std::env::var("TDL_PROGRAMS").ok().and_then(|v| v.parse().ok()).unwrap_or(20_000);
    let mut seed: u64 = std::env::var("TDL_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(33550);
    let mut next = || {
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let (mut ran, mut before, mut after) = (0u64, 0usize, 0usize);
    for _ in 0..n {
        let len = 1 + next() as usize % 40;
        let code: Vec<u32> = (0..len).map(|_| next() as u32).collect();
        let frames: Vec<(f32, f32)> = (0..6).map(|_| (SAMPLES[next() as usize % 12], (next() % 2000) as f32 / 250.0 - 4.0)).collect();
        if let Some((a, b)) = check(&code, next() % 2 == 0, &frames).unwrap_or_else(|m| panic!("{m}")) {
            ran += 1;
            before += a;
            after += b;
        }
    }
    println!("programs {ran} of {n}, values {before} -> {after}");
    assert!(ran * 10 > n * 8, "too few valid programs: {ran}");
}

/// Sizes at both levels. The numbers are facts about graphs, not about speed.
#[test]
fn measured_reductions() {
    let lib = "(module t)
(defn scaled [[v (Signal F32)] [gain F32] [offset F32]] (Signal F32) (+ (* v gain) offset))
(defn shaped [[v (Signal F32)] [sharp Bool] [gain F32]] (Signal F32)
  (let [soft (clamp (* v gain) 0.0 1.0) hard (min 1.0 (max 0.0 (* soft soft)))] (select sharp hard soft)))\n";
    let bank = "(defpatch main [[x (Signal F32)]]
  (let [rows (for [i (range 8) :key i]
          (let [v (shaped (scaled x (if (= i 0) 1.0 (f32 i)) -0.0) (= (mod i 2) 0) 1.0)]
            (td/boxSOP :id \"b\" :sizey v)))]
    (outputs :rows (separate-ports rows))))";
    let clean = "(defpatch main [[x (Signal F32)]] (let [m (td/constantCHOP :id \"m\" :const0value (* x 2.0))] (outputs :m m)))";
    let size = |body: &str| {
        let n = build(&format!("{lib}{body}"), &o1(&[]));
        let r = report(&n);
        (r.before.values, r.after.values, r.before.operators.unwrap(), n.graph.nodes.len(), n.graph.blockers.len())
    };
    let library = "(defn stage [[v (Signal F32)] [gain F32] [lift F32] [lo F32] [hi F32]] (Signal F32) (clamp (- (* v gain) lift) lo hi))
(defpatch main [[x (Signal F32)] [y (Signal F32)]]
  (let [a (stage x 1.0 0.0 0.0 1.0) b (stage a 1.0 0.0 0.0 1.0) c (stage y 2.0 0.0 0.0 1.0)
        smooth (lag b :key \"s\" :attack (seconds 0.1) :release (seconds 0.3))
        d (stage smooth 1.0 0.1 0.0 1.0)
        box (td/boxSOP :id \"box\" :sizex b :sizey c :sizez d)]
    (outputs :box box)))";
    // The numbers of docs/OPTIMIZER.md. The bank cannot be built at O0: `select` has no native form.
    assert_eq!(size(bank), (73, 35, 81, 42, 0));
    assert_eq!(size(library), (16, 9, 16, 9, 0));
    let (v0, v1, n0, n1, _) = size(clean);
    assert_eq!((v0, n0), (v1, n1), "nothing to gain in a minimal program");
}

#[test]
fn examples_keep_their_operators() {
    for f in ["stage", "cube", "wall", "touchdesigner/src/main", "audio-visual/src/main"] {
        let text = read(&format!("examples/{f}.tdl"));
        let libs = BTreeMap::new();
        let assets = BTreeMap::new();
        for patch in ["main", "wall"] {
            let job = Job { file: "e.tdl", text: &text, sources: &libs, patch, target: target(), budget: Budget::default(), strict: false };
            let p = Policy { level: Level::Open, rules: vec![], assets: &assets };
            let Ok(a) = job.native(&p, ROOT) else { continue };
            let b = ok(job.native_with(&p, ROOT, &o1(&[])));
            // The first column of the wall subtracts 0/12. Everything else has nothing to gain: `1.0 + 2.2*e` rounds twice.
            let gone: Vec<&str> = report(&b).eliminated.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(gone, if f == "wall" { vec!["wall/bars/i:0/wave/sub"] } else { vec![] }, "{f}");
            if gone.is_empty() {
                assert_eq!(a.graph.nodes, b.graph.nodes, "{f}: {:?}", report(&b).applied);
                assert_ne!(a.graph.fingerprint(), b.graph.fingerprint(), "the rules are part of the fingerprint");
            }
        }
    }
}

#[test]
fn command_line_and_configuration() {
    let d = tempfile::tempdir().unwrap();
    let toml = |more: &str| {
        format!("[project]\nid = \"p\"\nmain = \"m.tdl\"\nmodules = [\".\"]\n[target.stage]\nroot = \"/project1/box\"\n{more}")
    };
    std::fs::write(d.path().join("tdl.toml"), toml("")).unwrap();
    std::fs::write(d.path().join("m.tdl"), stage("1.0").replace("(module t)", "(module m)")).unwrap();
    let run = |args: &[&str]| {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_tdl"))
            .args(["--project", d.path().to_str().unwrap()])
            .args(args)
            .env("TDL_SCHEMAS", root().join("schemas"))
            .output()
            .unwrap();
        (o.status.code().unwrap(), serde_json::from_slice::<Value>(&o.stdout).unwrap_or(Value::Null))
    };
    let (_, plain) = run(&["build"]);
    assert!(plain.get("optimization").is_none() && plain["operators"] == 4, "{plain}");
    assert_eq!(run(&["build", "--emit", "optimization"]).0, 2);
    let (code, r) = run(&["build", "--emit", "optimization", "--opt-level", "O1"]);
    assert_eq!((code, &r["format"], &r["applied"][0]["rule"]), (0, &json!("tdl.optimization/2"), &json!("neutral-operand")), "{r}");
    std::fs::write(d.path().join("tdl.toml"), toml("[optimization]\nlevel = \"O1\"\n")).unwrap();
    let (_, v) = run(&["build"]);
    assert_eq!(
        (&v["operators"], &v["optimization"]["before"]["operators"], &v["optimization"]["after"]["operators"]),
        (&json!(3), &json!(4), &json!(3)),
        "{v}"
    );
    assert_eq!(run(&["build", "--opt-level", "O0"]).1["fingerprint"], plain["fingerprint"]);
    let (code, v) = run(&["explain", "main/a/mul"]);
    assert!(code == 0 && v.to_string().contains("neutral-operand: readers use main/x"), "{v}");
    // An override in the project protects its operator.
    std::fs::create_dir(d.path().join("overrides")).unwrap();
    let o = json!({"fields": {"main/a/mul": {"par.gain": {"value": {"mode": "constant", "value": 3.0}, "pin": false}}}, "tombstones": []});
    std::fs::write(d.path().join("overrides/stage.json"), o.to_string()).unwrap();
    assert_eq!(run(&["build"]).1["operators"], 4);
    std::fs::write(d.path().join("tdl.toml"), toml("[optimization]\nlevel = \"O9\"\n")).unwrap();
    assert_eq!(run(&["build"]).0, 2);
}
