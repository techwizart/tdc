//! What the offline analysis does not know limits only the analysis. A valid network compiles all the same, the simulator says `unsupported` instead of guessing, the
//! optimizer leaves alone what it does not know, and only strict mode refuses.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::compiler::{Job, Native};
use tdl::diag::Res;
use tdl::lower::{Level, Policy};
use tdl::native_sim::NativeSim;
use tdl::optimizer::{OptLevel, Options};
use tdl::rules::{Choice, Model};
use tdl::scalar::Lit;
use tdl::schema::Target;
use tdl::sim::{Sim, Val, coverage};

const DT: f64 = 1.0 / 60.0;

fn build(t: &Target, body: &str, level: OptLevel, strict: bool) -> Res<Native> {
    let text = format!("(module t)\n(defpatch main []\n  {body})");
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = Policy { level: Level::Open, rules: vec![], assets: &assets };
    let job = Job { file: "t.tdl", text: &text, sources: &libs, patch: "main", target: t, budget: Default::default(), strict };
    job.native_with(&policy, ROOT, &Options { level, ..Options::default() })
}

fn plain(t: &Target, body: &str) -> Native {
    let n = ok(build(t, body, OptLevel::O0, false));
    assert!(n.graph.blockers.is_empty(), "{body}: {:?}", n.graph.blockers);
    n
}

/// Values of the output `v` in some frames, by the program and by its operators. `a` and `b` are external operators with one sample.
fn frames(n: &Native, t: &Target, given: &[Option<f32>]) -> [Vec<Val>; 2] {
    let (mut logical, mut native) = (ok(Sim::new(&n.logical.program, t)), NativeSim::new(&n.graph, t));
    let (mut one, mut two) = (vec![], vec![]);
    let at = n.graph.outputs.iter().find(|o| o.0 == "v").unwrap().1[0].src.clone();
    for x in given {
        let all: BTreeMap<String, Lit> = x.iter().flat_map(|x| ["a", "b"].map(|k| (k.to_string(), Lit::F32(*x)))).collect();
        one.push(ok(logical.step(&all, None, DT)).output("v").unwrap().clone());
        // An external operator is no node of the graph, so nobody can give its value there.
        two.push(native.step(&BTreeMap::new(), DT).get(&at).cloned().unwrap_or(Val::Unsupported("no such operator".into())));
    }
    [one, two]
}

fn why(v: &Val) -> &str {
    if let Val::Unsupported(m) = v { m } else { panic!("{v:?} is a value") }
}

#[test]
fn every_operator_of_the_catalog_compiles_with_or_without_a_model() {
    let t = target();
    for (class, k) in t.catalog.classes.iter().filter(|(_, k)| k.family != "COMP") {
        let n = plain(t, &format!("(outputs :v (td/{class} :id \"x\"))"));
        assert_eq!(n.graph.nodes.len(), 1, "{class}");
        let modeled = t.adapters.classes.get(class).is_some_and(|k| k.model.is_some());
        let open = &n.logical.certificate;
        assert_eq!(open.unmodeled.contains_key(class), !t.adapters.classes.contains_key(class), "{class}");
        if !modeled {
            assert_eq!(coverage(&n.logical.program, t), "unsupported", "{class} of {}", k.family);
            frames(&n, t, &[None]).iter().for_each(|f| assert!(why(&f[0]).contains(class.as_str()), "{class}"));
        }
        // What is asked about the program names something in it, and never only that a model is missing.
        assert!(open.unresolved.iter().all(|u| u.contains("runs code")), "{class}: {:?}", open.unresolved);
    }
}

#[test]
fn a_configuration_that_a_model_does_not_cover_has_no_value() {
    let t = measured();
    let c = "(td/constantCHOP :id \"c\" :const0value 5.0)";
    for (body, word) in [
        // Parameters
        ("(td/constantCHOP :id \"x\")".to_string(), "unknown default"),
        ("(td/constantCHOP :id \"x\" :const0value 5.0 :const1value 6.0)".into(), "const1value"),
        ("(td/constantCHOP :id \"x\" :const0value (keep-observed))".into(), "const0value"),
        (format!("(td/limitCHOP :id \"x\" :inputs [{c}] :type \"loop\" :min 0.0 :max 1.0)"), "not modeled"),
        // Inputs
        (format!("(td/constantCHOP :id \"x\" :inputs [{c}] :const0value 1.0)"), "configuration"),
        (
            format!(
                "(td/lagCHOP :id \"x\" :inputs [{c} (td/constantCHOP :id \"d\" :const0value 1.0)] :lag1 (seconds 0.1) :lag2 (seconds 0.1))"
            ),
            "configuration",
        ),
        (
            format!("(td/mathCHOP :id \"x\" :inputs [{c} (none) (td/constantCHOP :id \"d\" :const0value 1.0)] :chopop \"add\")"),
            "empty input",
        ),
        (format!("(td/mathCHOP :id \"x\" :inputs [(none) {c}] :chopop \"add\")"), "empty input"),
        (format!("(td/mathCHOP :id \"x\" :inputs [{c} (td/constantCHOP :id \"d\" :const0value 1.0)])"), "joins 2 inputs"),
        ("(td/compositeTOP :id \"x\" :operand \"add\")".into(), "configuration"),
        // Switches, also those of the component around it
        ("(td/constantCHOP :id \"x\" :const0value 5.0 :flags {:lock true})".into(), "locked"),
        (format!("(component :class baseCOMP :id \"k\" :flags {{:bypass true}} {c})"), "bypassed"),
        (format!("(component :class baseCOMP :id \"k\" :flags {{:allow-cooking false}} {c})"), "stopped"),
    ] {
        let n = plain(t, &format!("(outputs :v {body})"));
        for f in frames(&n, t, &[None, None]) {
            assert!(why(&f[1]).contains(word), "{body}: {f:?}");
        }
        assert_eq!(coverage(&n.logical.program, t), "unsupported", "{body}");
    }
    // The same without the switch has a value.
    let n = plain(t, &format!("(outputs :v (component :class baseCOMP :id \"k\" {c}))"));
    assert!(frames(&n, t, &[None]).iter().all(|f| f[0].f32() == Some(5.0)) && coverage(&n.logical.program, t) == "modeled");
}

#[test]
fn a_value_that_touchdesigner_moves_is_not_calculated_as_it_was_written() {
    let of = |t: &Target, k: &str| {
        let n = plain(t, &format!("(outputs :v (td/crossTOP :id \"x\" :inputs [(external \"a\" TOP) (external \"b\" TOP)] :cross {k}))"));
        frames(&n, t, &[Some(2.0)])[0][0].clone()
    };
    assert_eq!(of(measured(), "0.5").f32(), Some(2.0));
    // The network is fine, and a warning says what TouchDesigner does.
    assert!(why(&of(measured(), "1.5")).contains("outside of its range"));
}

#[test]
fn an_operator_without_an_input_ignores_no_wire() {
    let n = plain(target(), "(outputs :v (td/boxSOP :id \"x\" :sizex 2.0 :inputs [(external \"a\" SOP)]))");
    assert!(why(&frames(&n, target(), &[Some(1.0)])[0][0]).contains("configuration"));
}

/// A frame without a value is no zero, and nothing goes on from the frame before it either.
#[test]
fn what_follows_from_an_unknown_frame_is_unknown() {
    let t = target();
    let known = "(td/nullTOP :id \"n\" :inputs [(external \"a\" TOP)])";
    let feedback = |of: &str| format!("(let [s {known} m {of} f (td/feedbackTOP :id \"f\" :inputs [s] :top (ref m))] (outputs :v f))");
    let n = plain(t, &feedback("(td/levelTOP :id \"m\" :inputs [s] :brightness1 2.0)"));
    let f = frames(&n, t, &[Some(1.0), Some(3.0), Some(0.0)])[0].clone();
    assert_eq!(f.iter().map(Val::f32).collect::<Vec<_>>(), [Some(0.0), Some(2.0), Some(6.0)]);
    // The first frame is the start. The second one follows from an operator without a model.
    let n = plain(t, &feedback("(td/blurTOP :id \"m\" :inputs [s])"));
    let f = frames(&n, t, &[Some(1.0), Some(1.0)])[0].clone();
    assert!(f[0].f32() == Some(0.0) && why(&f[1]).contains("blurTOP"), "{f:?}");
    assert_eq!(coverage(&n.logical.program, t), "unsupported", "one frame alone would look modeled");
    // Nothing names what is delayed.
    let n = plain(t, &format!("(let [s {known}] (outputs :v (td/feedbackTOP :id \"f\" :inputs [s])))"));
    assert!(frames(&n, t, &[Some(1.0)]).iter().all(|f| why(&f[0]).contains("names no operator")));
    // The memory of a lag, of the operator and of the language.
    let wire =
        "(defpatch main [] (outputs :v (td/lagCHOP :id \"l\" :inputs [(external \"a\" CHOP)] :lag1 (seconds 0.1) :lag2 (seconds 0.1))))";
    for text in [wire, "(defpatch main [[a (Signal F32)]] (outputs :v (lag a :key \"k\" :attack (seconds 0.1) :release (seconds 0.1))))"] {
        let (libs, text) = (BTreeMap::new(), format!("(module t)\n{text}"));
        let job = Job { file: "t.tdl", text: &text, sources: &libs, patch: "main", target: t, budget: Default::default(), strict: false };
        let l = ok(job.logical());
        let run = |given: [Option<f32>; 3]| {
            let mut s = ok(Sim::new(&l.program, t));
            given.map(|x| {
                let all = x.iter().map(|x| ("a".to_string(), Lit::F32(*x))).collect();
                ok(s.step(&all, None, DT)).output("v").unwrap().f32()
            })
        };
        let known = run([Some(1.0); 3]);
        assert!(known.iter().all(Option::is_some) && known[0] < known[1], "{text}: {known:?}");
        // The input is back in the third frame, but what the memory holds is not known any more.
        assert_eq!(run([Some(1.0), None, Some(1.0)]), [known[0], None, None], "{text}");
    }
}

#[test]
fn another_output_is_not_the_first_one() {
    let t = target();
    let n = plain(
        t,
        "(let [s (td/constantCHOP :id \"s\" :const0value 5.0)] (outputs :v (td/nullCHOP :id \"x\" :inputs [(port s 1)]) :w (port s 1)))",
    );
    assert_eq!(n.graph.node("main/x").unwrap().inputs[0].as_ref().unwrap().out, 1);
    assert!(frames(&n, t, &[None]).iter().all(|f| why(&f[0]).contains("secondary outputs")));
    let f = ok(ok(Sim::new(&n.logical.program, t)).step(&BTreeMap::new(), None, DT));
    assert!(why(f.output("w").unwrap()).contains("secondary outputs"));
}

#[test]
fn modeled_means_that_everything_was_evaluated() {
    let t = target();
    let c = "(td/constantCHOP :id \"c\" :const0value 5.0)";
    let of = |body: &str| coverage(&plain(t, body).logical.program, t);
    assert_eq!(of(&format!("(outputs :v {c})")), "modeled");
    // The output is known, but nobody evaluated the operator that sends something.
    let sends = "(td/oscoutCHOP :id \"o\" :resource \"desk\" :inputs [(td/constantCHOP :id \"d\" :const0value 1.0)])";
    assert_eq!(of(&format!("(let [o {sends}] (outputs :v {c}))")), "partial");
    assert_eq!(of(&format!("(outputs :v {c} :w (td/waveCHOP :id \"w\"))")), "partial");
    assert_eq!(of("(outputs :w (td/waveCHOP :id \"w\"))"), "unsupported");
}

/// A model takes a parameter that nobody set for one that changes nothing. That holds as long as TouchDesigner starts with such a value.
#[test]
fn what_a_model_leaves_out_changes_nothing_in_touchdesigner() {
    let t = measured();
    for (class, k) in &t.adapters.classes {
        let Some(Model::Combine { pre, gain, offset, .. }) = &k.model else { continue };
        let start = |p: &str| t.catalog.classes[class].params[p].default.as_ref().unwrap_or_else(|| panic!("{class}.{p}")).value.clone();
        gain.iter().for_each(|p| assert_eq!(start(p).as_f64(), Some(1.0), "{class}.{p}"));
        offset.iter().for_each(|p| assert_eq!(start(p).as_f64(), Some(0.0), "{class}.{p}"));
        pre.iter().for_each(|c: &Choice| assert_eq!(c.values[start(&c.param).as_str().unwrap()], "same", "{class}.{}", c.param));
    }
}

#[test]
fn the_optimizer_leaves_alone_what_it_does_not_know() {
    let t = target();
    // Equal operators, one that nobody reads, one with an effect, sparse inputs and a second output: with a model, the first two would be one.
    let body = r#"(let [a (td/waveCHOP :id "a" :amp 1.0) b (td/waveCHOP :id "b" :amp 1.0) unread (td/udpoutDAT :id "unread")
        o (td/oscoutCHOP :id "o" :resource "desk" :inputs [a]) x (td/mathCHOP :id "x" :inputs [(none) (port a 1) b] :gain 1.0)
        n1 (td/nullCHOP :id "n1" :inputs [x]) n2 (td/nullCHOP :id "n2" :inputs [x])]
      (outputs :v (+ (channel n1 0) (channel n2 0))))"#;
    let own =
        |n: &Native| -> Vec<Value> { n.graph.nodes.iter().filter(|x| !n.graph.generated.contains(&x.id)).map(|x| json!(x)).collect() };
    let (raw, best) = (ok(build(t, body, OptLevel::O0, false)), ok(build(t, body, OptLevel::O1, false)));
    assert_eq!((own(&raw).len(), own(&raw)), (7, own(&best)));
    assert_eq!(raw.logical.certificate.unmodeled, best.logical.certificate.unmodeled);
}

#[test]
fn strict_mode_refuses_what_is_unknown_and_nothing_else_does() {
    let t = target();
    let strict = |body: &str| build(t, body, OptLevel::O0, true).map(|_| ()).unwrap_err();
    let d = strict("(outputs :v (td/waveCHOP :id \"w\"))");
    assert_eq!((d.code.as_str(), d.message.as_str()), ("W312", "strict mode: main/w: effects and state of waveCHOP are unknown"));
    // A question about the program comes before a missing model.
    let d = strict("(outputs :v (td/waveCHOP :id \"w\") :x (td/nullCHOP :id \"n\" :inputs [(external \"cam\" CHOP)]))");
    assert!(d.message.contains("cycle through it"), "{}", d.message);
    ok(build(t, "(outputs :v (td/constantCHOP :id \"c\" :const0value 1.0))", OptLevel::O0, true));
}

#[test]
fn code_stays_a_question_about_the_program() {
    // No adapter describes the first one, but it exists to run code, which may read and change anything.
    for (class, unmodeled) in [("chopexecuteDAT", true), ("scriptCHOP", false)] {
        let open = plain(target(), &format!("(outputs :v (td/{class} :id \"x\"))")).logical.certificate;
        assert_eq!(open.unresolved, [format!("main/x: {class} runs code, so nobody knows its state and what it reads")]);
        assert_eq!(open.unmodeled.contains_key(class), unmodeled);
    }
}

#[test]
fn the_commands_count_missing_models_and_list_questions() {
    let d = tempfile::tempdir().unwrap();
    let many: String = (0..40).map(|i| format!("w{i} (td/waveCHOP :id \"w{i}\") ")).collect();
    let text = format!(
        "(module m)\n(defpatch main []\n  (let [{many}\n        n (td/nullCHOP :id \"n\" :inputs [(external \"cam\" CHOP)])]\n    (outputs :v w0 :n n)))\n"
    );
    std::fs::write(d.path().join("m.tdl"), text).unwrap();
    let schemas = root().join("schemas");
    let run = |args: &[&str]| {
        let (code, out) = run_tdl(d.path(), &[args, &["--schemas", schemas.to_str().unwrap()]].concat());
        assert_eq!(code, 0, "{out}");
        serde_json::from_str::<Value>(&out).unwrap()
    };
    let v = run(&["check", "m.tdl"]);
    assert_eq!(v["unmodeled"], json!({"waveCHOP": 40}));
    let open = v["unresolved"].as_array().unwrap();
    assert!(open.len() == 1 && open[0].as_str().unwrap().contains("\"cam\""), "{open:?}");
    assert_eq!((&v["can_be_sent"], &v["readiness"]["unresolved_count"]), (&json!(true), &json!(1)));
    assert_eq!(v.to_string().matches("waveCHOP").count(), 1, "one place for all of them");
    // Which ones they are stands in the program that the compiler made.
    let logical = run(&["build", "m.tdl", "--emit", "logical"]);
    assert_eq!(logical.to_string().matches("\"effects\":[\"Unknown\"]").count(), 40);
}

/// Delays keep a value without a model from the outputs for some frames. That makes it no known value, whatever their number.
#[test]
fn a_chain_of_delays_hides_no_unknown_value() {
    let t = target();
    let chain = |first: &str, n: usize| {
        let more = |k: usize| {
            format!("f{k} (td/feedbackTOP :id \"f{k}\" :inputs [s] :top (ref {}))", if k == 1 { "m".into() } else { format!("f{}", k - 1) })
        };
        let all: Vec<String> = (1..=n).map(more).collect();
        coverage(&plain(t, &format!("(let [s (external \"a\" TOP) m {first} {}] (outputs :v f{n}))", all.join(" "))).logical.program, t)
    };
    for n in 1..=5 {
        assert_eq!(chain("(td/levelTOP :id \"m\" :inputs [s] :brightness1 2.0)", n), "modeled", "{n}");
        assert_eq!(chain("(td/blurTOP :id \"m\" :inputs [s])", n), if n == 1 { "unsupported" } else { "partial" }, "{n}");
    }
}
