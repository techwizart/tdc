//! Executable coverage matrix for `tests/fixtures/acceptance.json`.
//! Every entry runs here and takes its expected value from the fixture. A3 outcomes are modeled on the
//! simulated host. F20 needs the optimizer. F28 needs TouchDesigner and stays pending.
use crate::common::rig::*;
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::client::{Approval, plan_change, recover};
use tdl::ir::{Program, Rhs};
use tdl::lower::Level;
use tdl::mock::Fault;
use tdl::scalar::Lit;
use tdl::sim::Sim;
use tdl::sync::Choice;

#[derive(Debug, PartialEq)]
enum Evidence {
    /// Checked completely offline.
    Offline,
    /// Checked against the simulated host. Live conformance is pending.
    Modeled,
    /// Not run: outside stage A.
    /// Not run: needs a real host.
    LivePending,
}
use Evidence::*;

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6
}

fn output(p: &Program, inputs: &[(&str, f32)], name: &str) -> f64 {
    let i: BTreeMap<String, Lit> = inputs.iter().map(|(k, v)| (k.to_string(), Lit::F32(*v))).collect();
    let mut s = ok(Sim::new(p, target()));
    f64::from(ok(s.step(&i, None, 1.0 / 60.0)).output(name).unwrap().f32().unwrap())
}

/// A project with one numeric field that starts at the given value.
fn depth(v: f64) -> tdl::graph::Graph {
    graph(&format!("(module t)\n(defpatch main [] (outputs :s (td/boxSOP :id \"col\" :sizez {v:?})))"))
}

fn f64_of(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
}

fn state_ids(p: &Program) -> BTreeSet<String> {
    p.states.iter().map(|s| s.id.clone()).collect()
}

fn check(id: &str, e: &Value) -> Evidence {
    let want = &e["expected"];
    let text = want.as_str().unwrap_or_default();
    let conflict =
        |w: &World, g: &tdl::graph::Graph| w.merge(g, &Default::default()).conflicts.first().map(|c| c.code.clone()).unwrap_or_default();
    match id {
        "F01" => {
            let c = target().catalog.counts();
            for k in ["classes", "fields", "ParMenuWithHint"] {
                assert_eq!(c[k], want[k], "{k}");
            }
            Offline
        }
        "F02" => {
            let s = "; Комментарий\r\n(module m)\r\n(def x 1.50) ; хвост\r\n";
            assert_eq!(ok(tdl::syntax::Cst::from_bytes("a.tdl", s.as_bytes())).print().as_bytes(), s.as_bytes());
            assert_eq!(text, "byte identical");
            Offline
        }
        "F03" => {
            assert_eq!(code(patch("[n (Signal Int)]", "(outputs :v (for [i (range n) :key i] i))")), text);
            Offline
        }
        "F04" => {
            let p = ok(compile(&read("examples/cube.tdl")));
            assert_eq!(json!(lags(&p)), want["lag_instances"]);
            Offline
        }
        "F05" => {
            let src = read("examples/cube.tdl");
            let mut w = World::new(&graph(&src));
            let p = ok(w.sync(&graph(&src.replace("2.2", "2.4")), &Default::default()));
            assert_eq!(json!(p.operations.len()), want["set_fields"]);
            let op = serde_json::to_value(&p.operations[0]).unwrap();
            for k in ["id", "field", "mode", "before", "after"] {
                assert_eq!(op[k], want[k], "{k}");
            }
            assert_eq!(op["kind"], "SetParam");
            assert_eq!(json!(p.state.values().filter(|s| *s != "keep").count()), want["reset"]);
            assert_eq!(want["recreated"], 0);
            Offline
        }
        "F06" => {
            let mut r = Rig::ready();
            assert_eq!(json!(r.change(&stage(2.0)).plan.operations.len()), want["operations"]);
            Modeled
        }
        "F07" | "F25" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            let (op, par) = if id == "F25" { ("scale1", "gain") } else { ("source1", "const0value") };
            r.host.borrow_mut().edit(op, par, json!(4.0)).unwrap();
            let writes = r.writes();
            assert_eq!(code(r.apply(&c)), text[..4]);
            assert_eq!(r.writes(), writes);
            Modeled
        }
        "F08" => {
            let mut w = World::new(&depth(f64_of(&e["base"])));
            w.edit("main/col", "sizez", f64_of(&e["live"]));
            assert_eq!(conflict(&w, &depth(f64_of(&e["source"]))), text);
            Offline
        }
        "F09" => {
            let base = depth(f64_of(&e["base"]));
            let mut w = World::new(&base);
            for v in e["live_steps"].as_array().unwrap() {
                w.edit("main/col", "sizez", f64_of(v));
                ok(w.sync(&base, &Default::default()));
            }
            ok(w.sync(&depth(f64_of(&e["new_template"])), &Default::default()));
            assert_eq!(json!(w.value("main/col", "sizez")), want["depth"]);
            assert_eq!(json!(w.base.overrides.count()), want["remaining_overrides"]);
            Offline
        }
        "F10" => {
            let mut w = World::new(&depth(f64_of(&e["base"])));
            w.base.overrides.set("main/col", "par.sizez", json!({"mode": "constant", "value": e["pin"]}), true);
            ok(w.sync(&depth(f64_of(&e["new_template"])), &Default::default()));
            assert_eq!(json!(w.value("main/col", "sizez")), want["depth"]);
            assert_eq!(json!(w.base.overrides.pins()), want["pins"]);
            Offline
        }
        "F11" => {
            let g = |v: &Value| {
                let ops: String = ["a", "b", "c", "d"].iter().map(|n| format!("{n} (td/constantTOP :id \"{n}\")\n")).collect();
                let (x, y) = (v[0].as_str().unwrap(), v[1].as_str().unwrap());
                graph(&format!(
                    "(module t)\n(defpatch main [] (let [{ops} m (td/crossTOP :id \"m\" :inputs [{x} {y}])] (outputs :m m :a a :b b :c c :d d)))"
                ))
            };
            let mut w = World::new(&g(&e["base"]));
            w.object("main/m").inputs = e["live"].as_array().unwrap().iter().map(|n| json!({"src": n, "out": 0})).collect();
            ok(w.sync(&g(&e["source"]), &Default::default()));
            let got: Vec<Value> = w.object("main/m").inputs.iter().map(|i| i["src"].clone()).collect();
            assert_eq!(json!(got), *want);
            Offline
        }
        "F12" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.fault(Fault::LoseReply);
            assert_eq!(code(r.apply(&c)), "E720");
            assert_eq!(code(r.apply(&c)), "E720");
            assert_eq!(r.writes(), 4);
            let mut client = r.client();
            let got = ok(recover(&mut client, r.store(), target()));
            assert_eq!((got[0].status.as_str(), got[0].phase.as_str(), r.writes()), ("applied", "confirmed", 4));
            assert_eq!(text, "status and snapshot before retry");
            Modeled
        }
        "F13" => {
            let src = "(rec [[a TOP] (td/crossTOP :id \"a\" :inputs [b f]) [b TOP] (td/levelTOP :id \"b\" :inputs [a]) [f TOP] (td/feedbackTOP :id \"f\" :top (ref b))] (outputs :v a))";
            assert_eq!(code(patch("", src)), text);
            // Without the instantaneous edge the delayed one is enough.
            let good = "(rec [[a TOP] (td/crossTOP :id \"a\" :inputs [f f]) [b TOP] (td/levelTOP :id \"b\" :inputs [a]) [f TOP] (td/feedbackTOP :id \"f\" :top (ref b))] (outputs :v b))";
            ok(patch("", good));
            Offline
        }
        "F14" => {
            let (a, b) = (f64_of(&e["base"][0]), f64_of(&e["base"][1]));
            let src = format!(
                "(module t)\n(defpatch main []\n (state a (Signal F32) :init {a:?} :clock :frame :key \"a\")\n (state b (Signal F32) :init {b:?} :clock :frame :key \"b\")\n (let [x (* 0.5 (prev b)) y (* 0.5 (prev a))] (next a x) (next b y) (outputs :x x :y y)))"
            );
            let p = ok(compile(&src));
            assert_eq!(json!([output(&p, &[], "x"), output(&p, &[], "y")]), json!([f64_of(&want[0]), f64_of(&want[1])]));
            Offline
        }
        "F15" => {
            let src = "(module t)\n(defpatch main [] (outputs :v (td/mathCHOP :id \"m\" :inputs [(td/constantCHOP :id \"c\")] :gain (py-expr F32 :source (asset \"x.pyexpr\") :reads [] :reason \"r\"))))";
            let assets = BTreeMap::from([("x.pyexpr".to_string(), "me.time.frame".to_string())]);
            assert_eq!(code(native_with(src, Level::Native, &["x.pyexpr"], assets)), text);
            Offline
        }
        "F16" => {
            // glslMAT has no confirmed uniform layout in the adapter file.
            assert!(!target().adapters.uniform_bindings.contains_key("glslMAT"));
            let src = "(module t)\n(extern shade :kind :glsl-material :operator :glslMAT :asset \"a.frag\" :inputs [] :outputs [MAT] :uniforms {:uGain F32} :reason \"r\")\n(defpatch main [] (outputs :m (shade :id \"s\" :uGain 1.0)))";
            let assets = BTreeMap::from([(
                "a.frag".to_string(),
                "uniform float uGain;\nout vec4 c;\nvoid main() { c = vec4(uGain); }\n".to_string(),
            )]);
            assert_eq!(code(native_with(src, Level::Declared, &["a.frag"], assets).and_then(|n| n.graph.require_applicable())), text);
            Offline
        }
        "F17" => {
            let src = "(module t)\n(defpatch main [] (let [c (td/constantCHOP :id \"c\" :const0value 1.0)] (outputs :v (td/mathCHOP :id \"m\" :inputs [c] :gain (td-expr F32 :reads {:s (ref c)} :body (* 2.0 (property :s :numChans)))))))";
            let g = ok(native_with(src, Level::References, &[], BTreeMap::new())).graph;
            let mut w = World::new(&g);
            for v in [1.0, 2.0] {
                w.object("main/m").evaluated.insert("gain".into(), json!(v));
                assert_eq!(json!(ok(w.sync(&g, &Default::default())).operations.len()), want["operations"]);
            }
            Offline
        }
        "F18" => {
            let g = |body: &str| {
                let src = "(module t)\n(extern f :kind :python-callback :operator :scriptCHOP :asset \"cb.py\" :entry \"onCook\" :inputs [CHOP] :outputs [CHOP] :state :none :effects [:host-code] :reason \"r\")\n(defpatch main [] (outputs :v (f (td/constantCHOP :id \"c\") :id \"s\")))";
                ok(native_with(
                    src,
                    Level::Declared,
                    &["cb.py"],
                    BTreeMap::from([("cb.py".to_string(), format!("def onCook(scriptOp):\n    {body}\n    return\n"))]),
                ))
                .graph
            };
            let mut w = World::new(&g("a = 1"));
            let o = w.live.objects.iter_mut().find(|o| o.content.is_some()).unwrap();
            o.content = o.content.take().map(|c| c.replace("a = 1", "a = 3"));
            assert_eq!(conflict(&w, &g("a = 2")), text);
            Offline
        }
        "F19" => {
            let m = "(define-syntax twice (syntax-rules () ((_ input) (let [shared input] (+ shared shared)))))";
            let src = format!(
                "(module t)\n{m}\n(defpatch main [[x (Signal F32)]] (let [shared 100.0] (outputs :v (twice (lag x :key \"k\" :attack (seconds 0.0) :release (seconds 0.0))) :s (* x shared))))"
            );
            let p = ok(compile(&src));
            assert_eq!(json!(lags(&p)), want["lag_instances"]);
            // A capture would multiply 100 into the first output.
            assert!(near(output(&p, &[("x", 0.5)], "v"), 1.0) && near(output(&p, &[("x", 0.5)], "s"), 50.0));
            assert_eq!(want["captures"], 0);
            Offline
        }
        "F20" => {
            assert_eq!(e["stage"], "B1");
            // Two equal products share one operator, and somebody turns its knob.
            let text =
                "(module t)\n(defpatch main [[x (Signal F32)]] (let [a (* x 2.0) b (* x 2.0) p (abs a) q (+ b x)] (outputs :p p :q q)))";
            let (libs, assets) = (BTreeMap::new(), BTreeMap::<String, String>::new());
            let policy = tdl::lower::Policy { level: tdl::lower::Level::Open, rules: vec![], assets: &assets };
            let job = tdl::compiler::Job {
                file: "f20.tdl",
                text,
                sources: &libs,
                patch: "main",
                target: target(),
                budget: Default::default(),
                strict: false,
            };
            let o1 = tdl::optimizer::Options { level: tdl::optimizer::OptLevel::O1, ..Default::default() };
            let g = ok(job.native_with(&policy, ROOT, &o1)).graph;
            let mut w = World::new(&g);
            w.edit("main/a/mul", "gain", 3.0);
            let m = w.merge(&g, &Default::default());
            assert_eq!(m.require_clean().unwrap_err().code, e["expected"].as_str().unwrap());
            assert_eq!(m.conflicts[0].shares, ["main/b/mul"]);
            Offline
        }
        "F21" => {
            let doc: Value = serde_json::from_str(&read("tests/fixtures/stage.json")).unwrap();
            let after: Value = serde_json::from_str(&read("tests/fixtures/stage_after.json")).unwrap();
            let live = ok(tdl::tdxn::read(&doc, "main", target()));
            let g = stage(3.0);
            assert_eq!(ok(tdl::tdxn::document(&ok(tdl::tdxn::snapshot_of(&g)), "tdl-spec/0.2")), after);
            let none = Default::default();
            let plan = |s: &tdl::snapshot::Snapshot| {
                ok(tdl::plan::build(&tdl::plan::Request { graph: &g, live: s, target: target(), deletes: &none, approvals: &none }))
            };
            let p = plan(&live);
            let fixture: Value = serde_json::from_str(&read("tests/fixtures/gain.plan.json")).unwrap();
            assert_eq!(serde_json::to_value(&p.operations).unwrap(), fixture["operations"]);
            assert_eq!(p.root, fixture["root"]);
            let next = ok(tdl::plan::apply_model(&live, &p, target(), &mut 0));
            assert!(plan(&next).operations.is_empty());
            assert!(plan(&ok(tdl::tdxn::read(&after, "main", target()))).operations.is_empty());
            Offline
        }
        "F22" | "F23" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            let a = r.approval(&c);
            let first = ok(r.apply_as(&c, &a));
            let writes = r.writes();
            if id == "F22" {
                let again = ok(r.apply_as(&c, &a));
                assert!(again.replayed && again.host_receipt == first.host_receipt);
            } else {
                let other = r.change(&stage(4.0));
                let b = Approval { plan_hash: other.plan_hash.clone(), revision: None, ..a };
                assert_eq!(code(r.apply_as(&other, &b)), text);
            }
            assert_eq!(r.writes(), writes);
            Modeled
        }
        "F24" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.host.borrow_mut().substitute("scale1").unwrap();
            assert_eq!(code(r.apply(&c)), text[..4]);
            assert_eq!((r.writes(), r.gain()), (3, json!(2.0)));
            Modeled
        }
        "F26" => {
            for f in [Fault::StopAfter { count: 0 }, Fault::Normalize { object: "scale1".into(), param: "gain".into(), value: json!(2.9) }]
            {
                let mut r = Rig::ready();
                let c = r.change(&stage(3.0));
                let base = r.store().base.clone();
                r.fault(f);
                assert_eq!(code(r.apply(&c)), text[..4]);
                assert_eq!(r.store().base, base);
            }
            Modeled
        }
        "F27" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.host.borrow_mut().restart(false);
            assert_eq!(code(r.apply(&c)), text);
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.host.borrow_mut().state.snapshot.objects[1].owner = None;
            assert_eq!(code(r.apply(&c)), text);
            assert_eq!(r.writes(), 3);
            Modeled
        }
        "F28" => LivePending,
        "F29" => {
            let env = "(defn envelope [[a (Signal F32)]] (Signal F32) (lag a :key \"env\" :attack (seconds 0.1) :release (seconds 0.1)))";
            let ids = |lets: &str| {
                state_ids(&ok(compile(&format!(
                    "(module t)\n{env}\n(defpatch main [[x (Signal F32)] [y (Signal F32)]] (let [{lets}] (outputs :l leftEnv :r rightEnv)))"
                ))))
            };
            let a = ids("leftEnv (envelope x) rightEnv (envelope y)");
            assert_eq!(a.len(), 2);
            assert_eq!(a, ids("rightEnv (envelope y) leftEnv (envelope x)"));
            Offline
        }
        "F30" => {
            for d in ["(defn f [[x F32]] F32 (f x))", "(defn f [[x F32]] F32 (g x))\n(defn g [[x F32]] F32 (f x))"] {
                assert_eq!(code(compile(&format!("(module t)\n{d}\n(defpatch main [] (outputs :v (f 1.0)))"))), text);
            }
            Offline
        }
        "F31" => {
            let src = read("examples/cube.tdl").replace("(let [e (envelope audio)", "(let [e audio");
            let g = "(module t)\n(defpatch main [[e (Signal F32)]] (outputs :w (+ 1.0 (* e 0.55)) :h (+ 1.0 (* e 2.2))))";
            // The box itself reports its sizes in the reference model.
            let p = ok(compile(&src));
            let mut s = ok(Sim::new(&p, target()));
            let f = ok(s.step(&BTreeMap::from([("audio".to_string(), Lit::F32(1.0))]), None, 1.0 / 60.0));
            let shape = f.output("body").unwrap().json();
            let p = ok(compile(g));
            let (w, h) = (output(&p, &[("e", 1.0)], "w"), output(&p, &[("e", 1.0)], "h"));
            let size: Vec<f64> = text.trim_start_matches('(').split(')').next().unwrap().split(',').map(|x| x.parse().unwrap()).collect();
            assert!(near(w, size[0]) && near(h, size[1]) && near(w, size[2]));
            for (k, v) in ["sizex", "sizey", "sizez"].iter().zip(&size) {
                let got = shape
                    .pointer(&format!("/{k}"))
                    .or_else(|| shape.pointer(&format!("/params/{k}")))
                    .or_else(|| shape.pointer(&format!("/shape/{k}")));
                assert!(near(f64_of(got.unwrap_or_else(|| panic!("{shape}"))), *v), "{k}");
            }
            Offline
        }
        "F32" => {
            let t: Value = serde_json::from_str(&read("tests/fixtures/lag.json")).unwrap();
            let src = format!(
                "(module t)\n(defpatch main [[x (Signal F32)]] (outputs :y (lag x :key \"k\" :attack (seconds {}) :release (seconds {}))))",
                t["attack"], t["release"]
            );
            let p = ok(compile(&src));
            let mut s = ok(Sim::new(&p, target()));
            for row in t["trace"].as_array().unwrap() {
                let f = ok(s.step(&BTreeMap::from([("x".to_string(), Lit::F32(f64_of(&row[0]) as f32))]), None, 1.0 / f64_of(&t["fps"])));
                assert!(near(f64::from(f.output("y").unwrap().f32().unwrap()), f64_of(&row[1])));
            }
            Offline
        }
        "F33" => {
            let free = graph("(module t)\n(defpatch main [] (outputs :s (td/boxSOP :id \"col\" :sizez (keep-observed))))");
            let mut w = World::new(&depth(2.0));
            assert!(ok(w.sync(&free, &Default::default())).operations.is_empty());
            w.edit("main/col", "sizez", 5.0);
            assert!(ok(w.sync(&free, &Default::default())).operations.is_empty());
            assert_eq!((w.base.overrides.count(), w.value("main/col", "sizez")), (0, 5.0));
            Offline
        }
        "F34" => {
            let mut w = World::new(&depth(1.0));
            w.edit("main/col", "sizez", 2.0);
            ok(w.sync(&depth(1.0), &Default::default()));
            assert_eq!(w.base.overrides.count(), 1);
            let m = w.merge(&depth(2.0), &Default::default());
            assert!(m.conflicts.is_empty() && m.overrides.count() == 0);
            Offline
        }
        "F35" => {
            let g = |t: &str| {
                let src = "(module t)\n(extern f :kind :python-callback :operator :scriptCHOP :asset \"cb.py\" :entry \"onCook\" :inputs [CHOP] :outputs [CHOP] :state :none :effects [:host-code] :reason \"r\")\n(defpatch main [] (outputs :v (f (td/constantCHOP :id \"c\") :id \"s\")))";
                ok(native_with(
                    src,
                    Level::Declared,
                    &["cb.py"],
                    BTreeMap::from([("cb.py".to_string(), format!("def onCook(scriptOp):\n    {t}\n"))]),
                ))
                .graph
            };
            let mut w = World::new(&g("pass"));
            w.live.objects.iter_mut().find(|o| o.content.is_some()).unwrap().consumers = None;
            // Reading consumers is part of the observation, so the base has to know the same state.
            w.base = tdl::sync::Base::confirm(&w.base.author.clone(), &Default::default(), &w.live, target());
            assert_eq!(code(w.sync(&g("return"), &Default::default())), text);
            Offline
        }
        "F36" => {
            let mut r = Rig::new();
            r.host
                .borrow_mut()
                .state
                .snapshot
                .objects
                .push(serde_json::from_value(json!({"name": "mine", "class": "nullCHOP", "handle": "u"})).unwrap());
            assert_eq!(code(r.try_change(&stage(2.0))), "E731");
            assert_eq!(r.writes(), 0);
            // Nothing was sent that could write. `protocol::f36_no_request_asks_for_a_destructive_import` watches all other ways.
            let calls = r.calls.take();
            assert!(!calls.is_empty());
            for c in &calls {
                assert!(["tdl_sim_hello", "tdl_sim_snapshot"].iter().any(|n| c["name"] == *n), "{c}");
            }
            Modeled
        }
        "F37" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.host.borrow_mut().state.denied_capabilities.push("object_identity".into());
            assert_eq!(code(r.apply(&c)), "E702");
            assert_eq!(r.writes(), 3);
            assert_eq!(text, "no unattended live mutation");
            Modeled
        }
        "F38" => {
            let mut r = Rig::ready();
            let c = r.change(&stage(3.0));
            r.fault(Fault::LoseReply);
            assert_eq!(code(r.apply(&c)), "E720");
            r.host.borrow_mut().restart(true);
            let mut client = r.client();
            assert_eq!(ok(recover(&mut client, r.store(), target()))[0].phase, "unknown");
            assert_eq!((r.writes(), r.base_gain()), (4, json!(2.0)));
            Modeled
        }
        "F39" => {
            let two = |after: &str| {
                patch(
                    "",
                    &format!(
                        "(let [c (td/constantCHOP :id \"c\") a (td/oscoutCHOP :id \"a\" :inputs [c] :netaddress \"h\") b (td/oscoutCHOP :id \"b\" :inputs [c] :netaddress \"h\" {after})] (outputs :a a :b b))"
                    ),
                )
            };
            assert_eq!(code(two("")), text);
            ok(two(":after [a]"));
            Offline
        }
        "F40" => {
            let src = |xs: &str| {
                let p = ok(compile(&format!(
                    "(module t)\n(defpatch main [[x (Signal F32)]] (let [p (for [i [{xs}] :key i] (lag x :key \"l\" :attack (seconds 0.1) :release (seconds 0.1))) q (for [i [{xs}] :key i] (lag x :key \"l\" :attack (seconds 0.1) :release (seconds 0.1)))] (outputs :p p :q q)))"
                )));
                assert_eq!(p.bindings.iter().filter(|b| matches!(b.rhs, Rhs::Lag { .. })).count(), 6);
                state_ids(&p)
            };
            let a = src("1 2 3");
            assert_eq!(a.len(), 6);
            assert_eq!(a, src("3 1 2"));
            Offline
        }
        other => panic!("{other} has no check; extend the matrix"),
    }
}

#[test]
fn every_fixture_is_covered() {
    let all: Vec<Value> = serde_json::from_str(&read("tests/fixtures/acceptance.json")).unwrap();
    assert_eq!(all.len(), 40);
    let mut rows = BTreeMap::new();
    let mut failed = vec![];
    for e in &all {
        let id = e["id"].as_str().unwrap().to_string();
        match std::panic::catch_unwind(|| check(&id, e)) {
            Ok(k) => {
                println!("{id} {k:?}: {}", e["case"].as_str().unwrap());
                rows.insert(id, format!("{k:?}"));
            }
            Err(_) => failed.push(id),
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
    let count = |k: &str| rows.values().filter(|v| *v == k).count();
    assert_eq!((rows.len(), count("LivePending")), (40, 1));
    assert_eq!(count("Offline") + count("Modeled"), 39);
    // The published table must say the same.
    let doc = read("docs/ACCEPTANCE.md");
    for (id, k) in &rows {
        let word = match k.as_str() {
            "Offline" => "offline",
            "Modeled" => "modeled, live pending",
            _ => "live pending",
        };
        let line = doc.lines().find(|l| l.starts_with(&format!("| {id} |"))).unwrap_or_else(|| panic!("{id} is not in docs/ACCEPTANCE.md"));
        assert!(line.contains(&format!("| {word} |")), "{line}");
    }
}

/// Arithmetic of the stage example in the reference model. This is not F28.
#[test]
fn scalar_sanity_for_the_stage_example() {
    for (gain, want) in [(2.0, 0.5), (3.0, 0.75)] {
        let src = read("examples/stage.tdl").replace(":gain 2.0", &format!(":gain {gain:?}"));
        assert!(near(output(&ok(compile(&src)), &[], "value"), want));
    }
}

#[test]
fn changes_from_the_document_need_a_real_snapshot() {
    let doc: Value = serde_json::from_str(&read("tests/fixtures/stage.json")).unwrap();
    let live = ok(tdl::tdxn::read(&doc, "main", target()));
    let mut r = Rig::ready();
    let c =
        plan_change(&stage(3.0), None, &live, &Default::default(), &Default::default(), &BTreeSet::new(), &Default::default(), target())
            .unwrap()
            .change
            .unwrap();
    assert_eq!(code(r.apply(&c)), "E712");
}

#[test]
fn choices_are_spelled_as_documented() {
    for (w, c) in [("source", Choice::Source), ("live", Choice::Live), ("pin", Choice::Pin)] {
        assert_eq!(serde_json::from_value::<Choice>(json!(w)).unwrap(), c);
    }
}

/// Reads the text of the tests on purpose: a test program knows only its own tests, not those of the other suites.
#[test]
fn traceability_names_existing_tests() {
    let doc = read("docs/TRACEABILITY.md");
    let in_dir = |d: &str| {
        let files = std::fs::read_dir(root().join(d)).unwrap().map(|e| e.unwrap().path());
        let tests = files.filter(|p| p.extension().is_some_and(|e| e == "rs"));
        tests.map(|p| (p.file_stem().unwrap().to_str().unwrap().to_string(), std::fs::read_to_string(&p).unwrap())).collect::<Vec<_>>()
    };
    let mut suites: BTreeMap<String, String> = in_dir("tests").into_iter().collect();
    // A file that the program does not name would be tests that never run.
    let program = suites.remove("suite").unwrap();
    assert!(suites.keys().all(|s| program.contains(&format!("\nmod {s};\n"))), "tests/suite.rs does not name every file of tests/");
    for (name, text) in in_dir("crates/tdc-schema/tests") {
        assert!(suites.insert(name.clone(), text).is_none(), "two files are called {name}.rs");
    }
    let mut seen = 0;
    for word in doc.split('`').skip(1).step_by(2) {
        let Some((suite, name)) = word.split_once("::") else { continue };
        // `schema::diff` and the like name library modules. Tests never share a name with them.
        let Some(text) = suites.get(suite).filter(|_| word != "schema::diff" && word != "file::name") else { continue };
        let at = text.find(&format!("fn {name}()")).unwrap_or_else(|| panic!("{word} does not exist"));
        assert!(
            text[..at].trim_end().ends_with(']') && text[..at].rsplit("\n\n").next().unwrap().contains("#[test]"),
            "{word} is not a test"
        );
        seen += 1;
    }
    assert!(seen > 80, "only {seen} references were found");
}
