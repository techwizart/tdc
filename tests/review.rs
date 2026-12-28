//! Regressions for the stage A code review. Each test names its finding. Hosts are simulated.
use crate::common::rig::*;
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tdl::client::{Store, recover, settle};
use tdl::journal::publish;
use tdl::mock::Fault;
use tdl::registry::Registry;
use tdl::schema::{Catalog, Target};
use tdl::tdxn;

fn macos() -> &'static Target {
    static T: std::sync::OnceLock<Target> = std::sync::OnceLock::new();
    T.get_or_init(|| ok(Registry::open(&root().join("schemas")).and_then(|r| r.target(Some("2025.33550-macos-arm64"), None))))
}

struct Out {
    code: i32,
    text: String,
}

impl Out {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("{e}: {}", self.text))
    }
    fn diag(&self) -> String {
        self.json()["diagnostics"][0]["code"].as_str().unwrap_or_default().to_string()
    }
}

fn tdl(dir: &Path, args: &[&str]) -> Out {
    let (code, text) = run_tdl(dir, args);
    Out { code, text }
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            stack.extend(std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()));
        } else {
            out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), std::fs::read(&p).unwrap());
        }
    }
    out
}

// ---- 1: identity of retained operators

#[test]
fn r01_recovery_does_not_adopt_a_replaced_untouched_operator() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    assert_eq!(c.plan.operations.len(), 1);
    r.fault(Fault::LoseReply);
    assert_eq!(code(r.apply(&c)), "E720");
    ok(r.host.borrow_mut().substitute("source1"));
    let before = r.store().base.clone();
    r.reopen();
    let mut client = r.client();
    let out = ok(recover(&mut client, r.store(), target()));
    assert!(out[0].problem.as_ref().unwrap().message.contains("main/source1 is a different object"), "{:?}", out[0]);
    // The status proves that the write happened, so nothing is left to ask. The base still does not move.
    assert_eq!((out[0].status.as_str(), out[0].phase.as_str()), ("applied", "partial"));
    assert_eq!(r.store().base, before, "the confirmed base survives");
    // The next plan reports the replacement as well.
    assert_eq!(code(r.try_change(&stage(3.0))), "E712");
}

#[test]
fn r01_normal_acknowledgement_and_settlement_check_every_operator() {
    // The replacement happens after the write and before the read-back.
    for object in ["source1", "result1", "scale1"] {
        let mut r = Rig::ready();
        let c = r.change(&stage(3.0));
        let before = r.store().base.clone();
        r.fault(Fault::Replace { object: object.into() });
        assert_eq!(code(r.apply(&c)), "E721", "{object}");
        assert_eq!(r.store().base, before, "{object}");
    }
    let mut r = Rig::ready();
    let empty = r.change(&stage(2.0));
    assert!(empty.plan.operations.is_empty());
    ok(r.host.borrow_mut().substitute("source1"));
    let before = r.store().base.clone();
    let mut client = r.client();
    assert_eq!(code(settle(&mut client, r.store(), &empty, target())), "E710");
    assert_eq!(r.store().base, before);
}

#[test]
fn r01_a_replacement_needs_a_named_decision() {
    let mut r = Rig::ready();
    ok(r.host.borrow_mut().substitute("source1"));
    let live = r.live();
    let base = r.store().base.clone().unwrap();
    assert_eq!(code(base.rebind(&live, &Default::default())), "E712", "the same session does not make a new handle acceptable");
    assert_eq!(code(base.rebind(&live, &BTreeSet::from(["main/scale1".to_string()]))), "E712");
    let next = ok(base.rebind(&live, &BTreeSet::from(["main/source1".to_string()])));
    assert_eq!(next.objects["main/source1"].handle, live.object("source1").unwrap().handle);
    assert_eq!(code(base.rebind(&live, &BTreeSet::from(["main/ghost".to_string()]))), "E201");
}

#[test]
fn r01_lost_ownership_is_not_a_deletion() {
    let mut r = Rig::ready();
    r.host.borrow_mut().state.snapshot.objects[0].owner = None;
    let base = r.store().base.clone().unwrap();
    assert_eq!(code(base.rebind(&r.live(), &Default::default())), "E712");
}

#[test]
fn r01_an_unexpected_operator_with_our_tag_never_enters_the_base() {
    let mut r = Rig::ready();
    let stray = {
        let mut h = r.host.borrow_mut();
        let mut o = h.state.snapshot.object("result1").unwrap().clone();
        (o.name, o.logical_id, o.handle) = ("stray".into(), Some("main/later".into()), Some("sim-1:stray".into()));
        h.state.snapshot.objects.push(o.clone());
        o
    };
    let c = r.change(&stage(3.0));
    ok(r.apply(&c));
    assert!(!r.store().base.as_ref().unwrap().objects.contains_key("main/later"));
    // A later program that uses the same id meets a conflict instead of taking the operator over.
    let mut g = stage(3.0);
    let mut n = g.nodes[2].clone();
    (n.id, n.name) = ("main/later".into(), "stray".into());
    g.nodes.push(n);
    assert_eq!(code(r.try_change(&g)), "E712");
    assert_eq!(r.live().object("stray"), Some(&stray));
}

// ---- 2: import output

#[test]
fn r02_import_never_overwrites_user_files() {
    let d = tempfile::tempdir().unwrap();
    let doc = root().join("examples/stage.tdxn");
    let args = |extra: &'static [&'static str]| [&["import", doc.to_str().unwrap(), "--out", "out"][..], extra].concat();
    for (name, text) in [("overlay.json", "mine"), ("imported.tdl", "; mine")] {
        let out = d.path().join("out");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join(name), text).unwrap();
        let before = files(&out);
        let r = tdl(d.path(), &args(&[]));
        assert_eq!((r.code, r.diag()), (2, "E801".into()), "{name}");
        assert_eq!(files(&out), before, "{name}: nothing was added or changed");
        let r = tdl(d.path(), &args(&["--replace"]));
        assert_eq!(r.code, 0, "{}", r.text);
        let after = files(&out);
        assert_eq!(after.len(), 2, "no temporary files stay behind: {after:?}");
        assert_ne!(after[Path::new(name)], text.as_bytes());
    }
}

#[test]
fn r02_an_interrupted_import_is_completed_and_a_race_is_lost_cleanly() {
    let d = tempfile::tempdir().unwrap();
    let doc = root().join("examples/stage.tdxn");
    let args = ["import", doc.to_str().unwrap(), "--out", "out"];
    assert_eq!(tdl(d.path(), &args).code, 0);
    let whole = files(&d.path().join("out"));
    // A crash between the two files leaves the overlay only, because the source is published last.
    std::fs::remove_file(d.path().join("out/imported.tdl")).unwrap();
    assert_eq!(tdl(d.path(), &args).code, 0);
    assert_eq!(files(&d.path().join("out")), whole);

    let race = tempfile::tempdir().unwrap();
    let target = race.path().join("a.json");
    let won: Vec<bool> = std::thread::scope(|s| {
        let t: Vec<_> = (0..8u8)
            .map(|i| {
                let (a, b) = (target.clone(), race.path().join("b.tdl"));
                s.spawn(move || publish(&[(a, vec![i; 5000]), (b, vec![i; 5000])], false).is_ok())
            })
            .collect();
        t.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(won.iter().filter(|w| **w).count(), 1, "{won:?}");
    let f = files(race.path());
    assert_eq!(f.len(), 2);
    assert_eq!(f[Path::new("a.json")], f[Path::new("b.tdl")], "both files come from the same writer");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]
    /// Any mix of existing files: either everything is published, or the directory is exactly as before.
    #[test]
    fn r02_publication_is_all_or_nothing(have in proptest::collection::vec(proptest::option::of(0u8..3), 3), replace: bool, blocked in proptest::option::of(0usize..3)) {
        let d = tempfile::tempdir().unwrap();
        let path = |i: usize| d.path().join(format!("sub{i}/f"));
        for (i, h) in have.iter().enumerate() {
            if let Some(h) = h {
                std::fs::create_dir_all(path(i).parent().unwrap()).unwrap();
                std::fs::write(path(i), [*h]).unwrap();
            }
        }
        // A file where a directory is needed makes one write impossible.
        if let Some(b) = blocked.filter(|b| have[*b].is_none()) {
            std::fs::write(d.path().join(format!("sub{b}")), "in the way").unwrap();
        }
        let before = files(d.path());
        let wanted: Vec<(PathBuf, Vec<u8>)> = (0..3).map(|i| (path(i), vec![0u8])).collect();
        match publish(&wanted, replace) {
            Ok(()) => {
                for (p, b) in &wanted { prop_assert_eq!(&std::fs::read(p).unwrap(), b); }
                if !replace {
                    for (p, b) in &before { prop_assert_eq!(&files(d.path())[p], b); }
                }
            }
            Err(e) => {
                prop_assert_eq!(&e.code, "E801");
                prop_assert_eq!(files(d.path()), before);
            }
        }
    }
}

// ---- 3: target of pending requests

#[test]
fn r03_a_pending_request_is_not_confirmed_with_another_catalog() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::LoseReply);
    assert_eq!(code(r.apply(&c)), "E720");
    let (before, journal) = (r.store().base.clone(), std::fs::read(r.dir.path().join("session/journal.jsonl")).unwrap());
    let mut client = r.client();
    let out = ok(recover(&mut client, r.store(), macos()));
    assert_eq!((out[0].problem.as_ref().unwrap().code.as_str(), out[0].status.as_str()), ("E401", "not asked"));
    assert_eq!(r.store().base, before);
    assert_eq!(std::fs::read(r.dir.path().join("session/journal.jsonl")).unwrap(), journal, "the journal is untouched");
    // The right catalog still resolves it.
    let out = ok(recover(&mut client, r.store(), target()));
    assert_eq!(out[0].phase, "confirmed");
}

#[test]
fn r03_apply_settle_and_host_platform_are_checked_too() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let a = r.approval(&c);
    let mut client = r.client();
    assert_eq!(code(tdl::client::apply(&mut client, r.store(), &c, &a, macos())), "E401");
    let empty = r.change(&stage(2.0));
    assert_eq!(code(settle(&mut client, r.store(), &empty, macos())), "E401");
    // The catalog fits the plan, but the host has become another one.
    r.fault(Fault::LoseReply);
    assert_eq!(code(r.apply(&c)), "E720");
    r.host.borrow_mut().state.snapshot.platform = Some("macOS arm64".into());
    let mut client = r.client();
    let out = ok(recover(&mut client, r.store(), target()));
    assert_eq!(out[0].problem.as_ref().unwrap().code, "E401");
    assert_eq!(r.store().journal.open_requests().len(), 1);
}

// ---- 4: Embody interface

/// Forwards to the simulated host and records tool calls.
struct Tap(tdl::mock::Local, std::rc::Rc<std::cell::RefCell<Vec<Value>>>, fn(&mut Value));

impl tdl::mcp::Transport for Tap {
    fn exchange(&mut self, m: &Value, wants: Option<u64>) -> Result<Vec<Value>, tdl::mcp::Lost> {
        if m["method"] == "tools/call" {
            self.1.borrow_mut().push(m["params"].clone());
        }
        let mut v = self.0.exchange(m, wants)?;
        v.iter_mut().for_each(self.2);
        Ok(v)
    }
}

fn embody(r: &Rig, edit: fn(&mut Value)) -> (Res<tdl::snapshot::Snapshot>, Vec<Value>) {
    let calls = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let tap = Tap(tdl::mock::Local(r.host.clone()), calls.clone(), edit);
    let mut c = ok(tdl::client::Client::connect(ok(tdl::mcp::Mcp::connect(Box::new(tap))), ok(tdl::client::Profile::named("embody"))));
    let s = c.snapshot(PROJECT, ROOT, target());
    (s, calls.take())
}

use tdl::diag::Res;

#[test]
fn r04_embody_is_called_with_its_real_signature() {
    let r = Rig::ready();
    let (s, calls) = embody(&r, |_| ());
    assert_eq!(calls, [json!({"name": "read_tdxn", "arguments": {"comp_path": ROOT, "include_dat_content": true}})]);
    let s = ok(s);
    assert_eq!((s.root.as_str(), s.objects.len(), s.synthetic_identity), (ROOT, 3, true));
}

#[test]
fn r04_wrong_networks_errors_and_interfaces_are_refused() {
    let r = Rig::ready();
    let other = |v: &mut Value| {
        for k in ["structuredContent"] {
            if v["result"][k]["tdn"].is_object() {
                v["result"][k]["tdn"]["network_path"] = json!("/project1/other");
            }
        }
    };
    assert_eq!(code(embody(&r, other).0), "E712");
    let failed = |v: &mut Value| {
        if v["result"]["structuredContent"].is_object() {
            v["result"]["structuredContent"] = json!({"error": "COMP not found"});
        }
    };
    assert_eq!(code(embody(&r, failed).0), "E701");
    // The interface that this project assumed earlier.
    let old = |v: &mut Value| {
        for t in v["result"]["tools"].as_array_mut().into_iter().flatten().filter(|t| t["name"] == "read_tdxn") {
            t["inputSchema"] = json!({"type": "object", "properties": {"op_path": {}}, "required": ["op_path"]});
        }
    };
    let (s, calls) = embody(&r, old);
    assert_eq!((code(s), calls.len()), ("E702".into(), 0), "nothing is sent to an unknown interface");
}

// ---- 5: strict validation

fn doc(ops: Value) -> Value {
    json!({"format": "tdxn", "version": "2.2", "generator": "t", "td_build": "2025.33550", "network_path": ROOT,
        "options": {"include_dat_content": false}, "operators": ops})
}

#[test]
fn r05_strict_validation_uses_every_known_contract() {
    let c = || json!({"name": "c", "type": "constantCHOP"});
    let top = || json!({"name": "t", "type": "constantTOP"});
    let math = |p: Value| json!({"name": "m", "type": "mathCHOP", "inputs": ["c"], "parameters": p});
    let cases = [
        (
            "family",
            json!([c(), {"name": "m", "type": "mathCHOP", "inputs": ["c"]}, {"name": "n", "type": "nullTOP", "inputs": ["m"]}]),
            "E320",
        ),
        ("number", json!([c(), math(json!({"gain": "abc"}))]), "E210"),
        ("switch", json!([{"name": "i", "type": "infoCHOP", "parameters": {"passive": 2}}]), "E210"),
        ("text", json!([{"name": "c", "type": "constantCHOP", "parameters": {"const0name": 4}}]), "E210"),
        ("arity", json!([c(), {"name": "n", "type": "nullCHOP", "inputs": ["c", "c"]}]), "E320"),
        ("slot", json!([c(), {"name": "n", "type": "nullCHOP", "inputs": [{"source": "c", "index": 3}]}]), "E320"),
        (
            "same slot twice",
            json!([c(), {"name": "m", "type": "mathCHOP", "inputs": [{"source": "c", "index": 0}, {"source": "c", "index": 0}]}]),
            "E320",
        ),
        ("missing input", json!([{"name": "n", "type": "nullCHOP"}]), "E320"),
        ("output", json!([c(), {"name": "n", "type": "nullCHOP", "inputs": [{"source": "c", "out": 1}]}]), "E320"),
        ("reference", json!([top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"top": "ghost"}}]), "E320"),
        (
            "reference family",
            json!([c(), top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"top": "c"}}]),
            "E210",
        ),
        ("expression reference", json!([c(), math(json!({"gain": "=op('ghost')[0]"}))]), "E320"),
        ("bind reference", json!([c(), math(json!({"gain": "~op('ghost').par.gain"}))]), "E320"),
        ("empty expression", json!([c(), math(json!({"gain": "="}))]), "E210"),
        ("pulse driver", json!([top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"resetpulse": "=1"}}]), "E210"),
        ("stored pulse", json!([top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"resetpulse": true}}]), "E210"),
    ];
    for (what, ops, want) in cases {
        let d = doc(ops);
        assert_eq!(code(tdxn::check(&d, target())), want, "{what}");
        // The tolerant reader keeps the same document, unless it cannot be represented at all.
        if what != "same slot twice" {
            ok(tdxn::read(&d, "main", target()));
        }
    }
    for good in [
        json!([c(), math(json!({"gain": 2})), {"name": "n", "type": "nullCHOP", "inputs": ["m"]}]),
        json!([c(), math(json!({"gain": "=op('c')[0] * me.time.frame"}))]),
        json!([top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"top": "t"}}]),
        json!([top(), {"name": "f", "type": "feedbackTOP", "inputs": ["t"], "parameters": {"top": "../elsewhere/x*"}}]),
    ] {
        ok(tdxn::check(&doc(good), target()));
    }
}

#[test]
fn r05_hints_and_gaps_stay_unknown() {
    let d = doc(json!([
        {"name": "c", "type": "constantCHOP"},
        {"name": "m", "type": "mathCHOP", "inputs": ["c"], "parameters": {"chopop": "brandnew"}},
        {"name": "w", "type": "audiofileinCHOP", "inputs": ["c"]},
    ]));
    let open = ok(tdxn::validate(&d, target())).join("\n");
    assert!(open.contains("brandnew") && open.contains("inputs of audiofileinCHOP are not described"), "{open}");
    // The same facts reject once the evidence is strong enough.
    let (mut c, a) = target().clone().into_parts();
    let menu = c.classes.get_mut("mathCHOP").unwrap().params.get_mut("chopop").unwrap().menu.as_mut().unwrap();
    (menu.closed, menu.evidence) = (true, tdl::schema::Evidence::Declared);
    let gain = c.classes.get_mut("mathCHOP").unwrap().params.get_mut("gain").unwrap();
    gain.range = Some(tdl::schema::Fact { value: json!([0.0, 1.0]), evidence: tdl::schema::Evidence::Declared, source: "test".into() });
    let strong = ok(Target::new(c, a));
    assert_eq!(code(tdxn::check(&d, &strong)), "E313");
    let loud =
        doc(json!([{"name": "c", "type": "constantCHOP"}, {"name": "m", "type": "mathCHOP", "inputs": ["c"], "parameters": {"gain": 7}}]));
    assert_eq!(code(tdxn::check(&loud, &strong)), "E313");
    ok(tdxn::check(&loud, target()));
}

// ---- 6: unknown operators

#[test]
fn r06_unknown_operators_survive_import_plan_and_reexport() {
    let d = tempfile::tempdir().unwrap();
    let text = format!(
        "# written by hand\nformat: tdxn\nversion: '2.2'\ngenerator: someone\ntd_build: '2025.33550'\nnetwork_path: {ROOT}\noptions:\n  include_dat_content: true\noperators:\n\
         - name: src\n  type: constantCHOP\n  parameters:\n    const0value: 0.25\n\
         - name: fut\n  type: futureCHOP\n  inputs: [src]\n  parameters:\n    warp: '=me.time.frame'\n    level: 3\n  tags: [keep]\n  dat_content: hello\n  dat_content_format: text\n\
         - name: out\n  type: nullCHOP\n  inputs: [fut]\n"
    );
    std::fs::write(d.path().join("p.tdxn"), &text).unwrap();
    let r = tdl(d.path(), &["import", "p.tdxn", "--out", "out"]);
    assert_eq!(r.code, 0, "{}", r.text);
    let v = r.json();
    assert_eq!(v["strict_validation"]["code"], "E301", "the gap is stated");
    assert!(v["report"].to_string().contains("futureCHOP"), "{}", v["report"]);
    let overlay: Value = serde_json::from_slice(&std::fs::read(d.path().join("out/overlay.json")).unwrap()).unwrap();
    assert_eq!(overlay["original"], json!(text), "comments and notation are kept");
    let back = ok(restored(&overlay));
    let again = ok(tdxn::export(&back, "someone", target()));
    let first = ok(tdxn::parse(&text));
    for (a, b) in first["operators"].as_array().unwrap().iter().zip(again["operators"].as_array().unwrap()) {
        assert_eq!(a, b);
    }
    // The program neither claims, changes nor deletes the unknown operator.
    let p = tdl(d.path(), &["plan", "out/imported.tdl", "--against", "p.tdxn"]);
    assert_eq!((p.code, p.json()["operations"].clone()), (0, json!([])), "{}", p.text);
}

#[test]
fn r06_an_owned_operator_of_unknown_class_is_never_deleted() {
    let mut w =
        World::new(&graph("(module t)\n(defpatch main [] (outputs :a (td/constantCHOP :id \"a\") :b (td/constantCHOP :id \"b\")))"));
    w.object("main/b").class = "futureCHOP".into();
    let p = tdl::plan::build(&tdl::plan::Request {
        graph: &graph("(module t)\n(defpatch main [] (outputs :a (td/constantCHOP :id \"a\")))"),
        live: &w.live,
        target: target(),
        deletes: &BTreeSet::from(["main/b".to_string()]),
        approvals: &BTreeSet::new(),
    });
    assert_eq!(code(p), "E731");
}

// ---- 7: readiness

#[test]
fn r07_compiling_is_not_readiness() {
    let d = tempfile::tempdir().unwrap();
    let check = |body: &str| {
        std::fs::write(d.path().join("m.tdl"), format!("(module m)\n(defpatch main [[x (Signal F32)]] (outputs :v {body}))\n")).unwrap();
        let v = tdl(d.path(), &["check", "m.tdl"]).json();
        assert_eq!(v["readiness"]["unresolved_count"], v["unresolved"].as_array().unwrap().len());
        assert_eq!((&v["readiness"]["safe_to_apply"], &v["readiness"]["live_conformance"]), (&json!(false), &json!("unknown")));
        assert!(v.get("native").is_none(), "the old field read like a promise");
        v["readiness"].clone()
    };
    let known = check("(td/constantCHOP :id \"c\" :const0value 1.0)");
    assert_eq!(
        (&known["lowering"], &known["structural_validation"], &known["simulation"]),
        (&json!("complete"), &json!("passed"), &json!("modeled"))
    );
    let unknown = check("(td/waveCHOP :id \"w\")");
    assert_eq!(
        (&unknown["lowering"], &unknown["structural_validation"], &unknown["simulation"]),
        (&json!("complete"), &json!("partial"), &json!("unsupported"))
    );
    assert!(unknown["unresolved_count"].as_u64().unwrap() > 0);
    let blocked = check("(iterate [y x] :max 3 (* y 0.5))");
    assert_eq!((&blocked["lowering"], &blocked["simulation"]), (&json!("blocked"), &json!("modeled")));
    // A gap that only the validator sees is counted as well.
    let ext = check("(td/nullCHOP :id \"n\" :inputs [(external \"cam\" CHOP)])");
    assert!(ext["unresolved_count"].as_u64().unwrap() > 0 && ext["structural_validation"] == "partial");
}

#[test]
fn r07_only_a_full_plan_on_a_host_can_be_safe_and_it_says_modeled() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("src")).unwrap();
    for f in ["tdl.toml", "src/main.tdl"] {
        std::fs::copy(root().join("examples/project").join(f), d.path().join(f)).unwrap();
    }
    assert_eq!(tdl(d.path(), &["mock", "init"]).code, 0);
    let r = tdl(d.path(), &["plan"]).json()["readiness"].clone();
    assert_eq!((&r["safe_to_apply"], &r["live_conformance"]), (&json!(true), &json!("modeled")), "{r}");
    let file = tdl(d.path(), &["plan", "--against", root().join("examples/stage.tdxn").to_str().unwrap()]).json()["readiness"].clone();
    assert_eq!(file["safe_to_apply"], false);
    let toml = std::fs::read_to_string(d.path().join("tdl.toml")).unwrap().replace("mutations = true", "mutations = false");
    std::fs::write(d.path().join("tdl.toml"), toml).unwrap();
    let off = tdl(d.path(), &["plan"]).json()["readiness"].clone();
    assert!(off["safe_to_apply"] == false && off["reasons"].to_string().contains("disabled"), "{off}");
}

// ---- 8, 9, 11: schema

#[test]
fn r08_a_rebuilt_target_has_its_own_fingerprint() {
    let t = target().clone();
    let before = t.fingerprint();
    let (mut c, a) = t.into_parts();
    c.classes.get_mut("mathCHOP").unwrap().params.remove("integer");
    let t = ok(Target::new(c, a));
    assert_ne!(t.fingerprint(), before);
    assert_eq!(t.clone().fingerprint(), t.fingerprint());
}

#[test]
fn r09_schema_changes_under_one_version_need_a_review() {
    let base = target().catalog.clone();
    let review = |edit: &dyn Fn(&mut Catalog)| {
        let mut c = base.clone();
        edit(&mut c);
        let d = tdl::schema::diff(&base, &c);
        assert_eq!(d["target_changed"], false);
        (d["catalog_changed"].as_bool().unwrap(), d["compatibility_review_required"].as_bool().unwrap())
    };
    fn gain(c: &mut Catalog) -> &mut tdl::schema::Param {
        c.classes.get_mut("mathCHOP").unwrap().params.get_mut("gain").unwrap()
    }
    let fact = |v: Value| Some(tdl::schema::Fact { value: v, evidence: tdl::schema::Evidence::Hint, source: "t".into() });
    assert_eq!(review(&|_| ()), (false, false));
    type Edit<'a> = &'a dyn Fn(&mut Catalog);
    let edits: [(&str, Edit); 11] = [
        ("removed class", &|c| drop(c.classes.remove("mathCHOP"))),
        ("renamed class", &|c| {
            let k = c.classes.remove("mathCHOP").unwrap();
            c.classes.insert("maths2CHOP".into(), k);
        }),
        ("removed parameter", &|c| drop(c.classes.get_mut("mathCHOP").unwrap().params.remove("gain"))),
        ("type", &|c| gain(c).ty = "ParInt".into()),
        ("menu", &|c| {
            let m = c.classes.get_mut("mathCHOP").unwrap().params.get_mut("chopop").unwrap().menu.as_mut().unwrap();
            m.values.pop();
        }),
        ("unit", &|c| {
            gain(c).unit = Some(tdl::schema::Fact { value: "seconds".into(), evidence: tdl::schema::Evidence::Hint, source: "t".into() })
        }),
        ("default", &|c| gain(c).default = fact(json!(2.0))),
        ("range", &|c| gain(c).range = fact(json!([0, 1]))),
        ("inheritance", &|c| c.classes.get_mut("mathCHOP").unwrap().parent = "nullCHOP".into()),
        ("group", &|c| {
            let g = c.classes.values_mut().find(|k| !k.groups.is_empty()).unwrap();
            g.groups.pop_first();
        }),
        ("type mapping", &|c| drop(c.types.insert("ParFloat".into(), "Par['int']".into()))),
    ];
    for (what, e) in edits {
        assert_eq!(review(e), (true, true), "{what}");
    }
    // Additions are visible but do not invalidate a program.
    assert_eq!(
        review(&|c| {
            let k = c.classes["nullCHOP"].clone();
            c.classes.insert("newCHOP".into(), k);
        }),
        (true, false)
    );
}

#[test]
fn r11_a_new_build_says_what_to_do() {
    let (mut c, a) = target().clone().into_parts();
    c.build = "2099.1".into();
    let d = Target::new(c, a).err().unwrap();
    assert_eq!(d.code, "E401");
    assert!(d.fixes[0].message.contains("schema diff") && d.fixes[0].message.contains("2099.1"), "{:?}", d.fixes);
}

// ---- 10: lock file

#[test]
fn r10_the_old_lock_survives_until_the_new_one_is_complete() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/main.tdl"), "(module m)\n(defpatch main [] (outputs :v 1.0))\n").unwrap();
    let manifest =
        |second: &str| format!("[project]\nid = \"p\"\n[target.a]\nroot = \"/a\"\n[target.b]\nroot = \"/b\"\ncatalog = \"{second}\"\n");
    let set = |second: &str| std::fs::write(d.path().join("tdl.toml"), manifest(second)).unwrap();
    let lock = d.path().join("tdl.lock");
    set("2025.33550-macos-arm64");
    assert_eq!(tdl(d.path(), &["--target", "a", "lock"]).code, 0);
    let good = std::fs::read(&lock).unwrap();
    // Regeneration fails halfway: the second target has no catalog.
    set("2025.33550-nowhere");
    assert_eq!(tdl(d.path(), &["--target", "a", "lock"]).diag(), "E401");
    assert_eq!(std::fs::read(&lock).unwrap(), good);
    // No moment without a lock: a read-only directory would make removal impossible, so replacement must not need it.
    set("2025.33550-windows");
    #[cfg(unix)]
    let inode = |p: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap());
    let old = std::fs::File::open(&lock).unwrap();
    #[cfg(unix)]
    let was = inode(&lock);
    assert_eq!(tdl(d.path(), &["--target", "a", "lock"]).code, 0);
    #[cfg(unix)]
    assert_ne!(inode(&lock), was, "a finished file took the place of the old one");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut &old, &mut text).unwrap();
    assert_eq!(text.as_bytes(), good, "the old file was never truncated");
    // An outdated or damaged lock does not prevent a new one, but every other command refuses it.
    std::fs::write(&lock, "abi = 3").unwrap();
    assert_eq!(tdl(d.path(), &["--target", "a", "check"]).diag(), "E401");
    assert_eq!(tdl(d.path(), &["--target", "a", "lock"]).code, 0);
    assert_eq!(tdl(d.path(), &["--target", "a", "check"]).code, 0);
}

// ---- generated protocol histories

#[derive(Clone, Copy, Debug)]
enum Step {
    /// Program change and apply. The number selects what goes wrong.
    Apply(u8, u8),
    Recover,
    /// Recovery with the catalog of the other platform.
    RecoverElsewhere,
    Dismiss,
    ManualEdit(u8, u8),
    Substitute(u8),
    TakeOwnership(u8),
    /// The user connects their own unknown operator to a managed one.
    External(u8),
    Reopen,
    /// Accept the replacements that the base does not know, by name.
    Adopt,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        24 => (0u8..5, 0u8..6).prop_map(|(a, b)| Step::Apply(a, b)),
        8 => Just(Step::Recover),
        5 => Just(Step::RecoverElsewhere),
        3 => Just(Step::Dismiss),
        5 => (0u8..3, 0u8..5).prop_map(|(a, b)| Step::ManualEdit(a, b)),
        4 => (0u8..3).prop_map(Step::Substitute),
        1 => (0u8..3).prop_map(Step::TakeOwnership),
        2 => (0u8..3).prop_map(Step::External),
        2 => Just(Step::Reopen),
        7 => Just(Step::Adopt),
    ]
}

const NAMES: [&str; 3] = ["source1", "scale1", "result1"];

#[derive(Debug, Default)]
struct Seen {
    confirmed: usize,
    unknown: usize,
    refused_identity: usize,
    refused_target: usize,
}

/// Runs one history on the real client and checks the safety properties after every step.
fn protocol_history(steps: &[Step], seen: &mut Seen) -> Result<(), String> {
    let mut r = Rig::ready();
    let future = json!({"name": "mine", "class": "futureCHOP", "handle": "u1", "inputs": [], "params": {"warp": {"mode": "expression", "expr": "1"}}, "opaque": {"x": 1}});
    let mut mine: tdl::snapshot::Object = serde_json::from_value(future).unwrap();
    r.host.borrow_mut().state.snapshot.objects.push(mine.clone());
    // Handles that a person or a confirmed creation has accepted.
    let handles = |r: &Rig| -> BTreeMap<String, Option<String>> {
        NAMES.iter().map(|n| (format!("main/{n}"), r.host.borrow().state.snapshot.object(n).and_then(|o| o.handle.clone()))).collect()
    };
    let accepted = std::cell::RefCell::new(handles(&r));
    for (i, s) in steps.iter().enumerate() {
        let before = r.store().base.clone().unwrap();
        let writes = r.writes();
        let open = r.store().journal.open_requests().len();
        match *s {
            Step::Apply(gain, fault) => {
                let Ok(c) = r.try_change(&stage(1.0 + f64::from(gain))) else { continue };
                if c.plan.operations.is_empty() {
                    let mut client = r.client();
                    let _ = settle(&mut client, r.store(), &c, target());
                } else {
                    match fault {
                        0 => r.fault(Fault::LoseReply),
                        1 => r.fault(Fault::LoseRequest),
                        2 => r.fault(Fault::Replace { object: NAMES[usize::from(gain) % 3].into() }),
                        _ => {}
                    }
                    match r.apply(&c) {
                        Ok(_) => seen.confirmed += 1,
                        Err(e) if e.code == "E720" => seen.unknown += 1,
                        Err(e) if e.code == "E721" => seen.refused_identity += 1,
                        Err(_) => {}
                    }
                    r.host.borrow_mut().state.faults.clear();
                    if open > 0 && r.writes() != writes {
                        return Err(format!("step {i}: wrote while a request was open"));
                    }
                    if r.writes() > writes + c.plan.operations.len() as u64 {
                        return Err(format!("step {i}: wrote more than once"));
                    }
                }
            }
            Step::Recover | Step::RecoverElsewhere => {
                let other = matches!(s, Step::RecoverElsewhere);
                let mut client = r.client();
                let out = recover(&mut client, r.store(), if other { macos() } else { target() }).map_err(|e| e.to_string())?;
                for x in &out {
                    seen.confirmed += usize::from(x.phase == "confirmed");
                    seen.refused_identity += usize::from(x.problem.as_ref().is_some_and(|p| p.message.contains("different object")));
                }
                if other {
                    seen.refused_target += out.len();
                    if r.store().base.as_ref() != Some(&before) || r.store().journal.open_requests().len() != open {
                        return Err(format!("step {i}: another platform resolved a request"));
                    }
                }
                if r.writes() != writes {
                    return Err(format!("step {i}: recovery wrote"));
                }
            }
            Step::Dismiss => {
                for k in r.store().journal.open_requests() {
                    let _ = r.store().journal.dismiss(&k, "test");
                }
            }
            Step::ManualEdit(n, v) => {
                let (n, p) = [("source1", "const0value"), ("scale1", "gain"), ("scale1", "postoff")][usize::from(n)];
                let _ = r.host.borrow_mut().edit(n, p, json!(f64::from(v)));
            }
            Step::Substitute(n) => {
                let _ = r.host.borrow_mut().substitute(NAMES[usize::from(n)]);
            }
            Step::TakeOwnership(n) => {
                let mut h = r.host.borrow_mut();
                if let Some(o) = h.state.snapshot.objects.iter_mut().find(|o| o.name == NAMES[usize::from(n)]) {
                    o.owner = if o.owner.is_some() { None } else { Some(tdl::snapshot::owner_tag(PROJECT)) };
                }
            }
            Step::External(n) => {
                mine.inputs = vec![json!({"src": NAMES[usize::from(n)], "out": 0})];
                let mut h = r.host.borrow_mut();
                *h.state.snapshot.objects.iter_mut().find(|o| o.name == "mine").unwrap() = mine.clone();
            }
            Step::Reopen => r.reopen(),
            Step::Adopt => {
                if open > 0 {
                    continue;
                }
                let live = r.live();
                let changed = before
                    .objects
                    .iter()
                    .filter(|(id, k)| live.by_id(id).is_some_and(|o| o.handle != k.handle))
                    .map(|x| x.0.clone())
                    .collect();
                if let Ok(b) = before.rebind(&live, &changed) {
                    r.store().save_base(b).map_err(|e| e.to_string())?;
                    for id in &changed {
                        accepted.borrow_mut().insert(id.clone(), live.by_id(id).unwrap().handle.clone());
                    }
                }
            }
        }
        let base = r.store().base.clone().unwrap();
        for (id, k) in &base.objects {
            if accepted.borrow().get(id) != Some(&k.handle) {
                return Err(format!("step {i} {s:?}: the base took over {id} as {:?}", k.handle));
            }
        }
        if r.host.borrow().state.snapshot.object("mine") != Some(&mine) {
            return Err(format!("step {i} {s:?}: the user's operator changed"));
        }
        // The confirmed base on disk is always the one in memory.
        if Store::read_base(&r.dir.path().join("session")).map_err(|e| e.to_string())? != Some(base) {
            return Err(format!("step {i}: base file differs"));
        }
    }
    Ok(())
}

fn protocol_campaign(cases: u32) {
    use proptest::test_runner::*;
    let seen = std::cell::RefCell::new(Seen::default());
    let config = Config { cases, failure_persistence: None, max_shrink_iters: 2_000, ..Config::default() };
    let mut r = TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &[7; 32]));
    let got =
        r.run(&proptest::collection::vec(step(), 1..20), |s| protocol_history(&s, &mut seen.borrow_mut()).map_err(TestCaseError::fail));
    let s = seen.into_inner();
    println!("{cases} protocol histories: {s:?}");
    got.unwrap();
    let n = cases as usize;
    assert!(s.confirmed > n / 2 && s.unknown > n / 10 && s.refused_identity > n / 20 && s.refused_target > n / 50, "weak coverage: {s:?}");
}

#[test]
fn protocol_histories_keep_identity_and_data() {
    protocol_campaign(150);
}

#[test]
#[ignore = "extended target: 10,000 histories"]
fn extended_protocol_histories() {
    protocol_campaign(10_000);
}
