//! Components from `.tox` files: what the compiler knows about them without TouchDesigner.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::custom::{Custom, Tox, class_name};
use tdl::diag::Res;
use tdl::graph::{Driver, Graph, TOX};
use tdl::lower::{AssetRule, Level, Policy};
use tdl::optimizer::{OptLevel, Options};
use tdl::plan::{Request, build as plan};
use tdl::schema::Target;
use tdl::snapshot::Snapshot;

const PATH: &str = "parts/pulse.tox";

fn told(ty: &str, default: Value) -> Value {
    json!({"type": ty, "label": "x", "page": "Pulse", "style": &ty[3..], "default": default})
}

/// What the bridge would say about a file with this text. No real file is needed: nothing here reads what is inside.
fn list(file: &str, class: &str, outputs: &[&str], params: Value) -> String {
    let sha = tdl::canon::sha256_hex(file.as_bytes());
    let interface = json!({"label": "Base", "family": "COMP", "custom": true, "min_inputs": 0, "max_inputs": 1, "outputs": outputs.len(), "params": params});
    json!({"format": "tdl.custom/2", "build": target().catalog.build, "classes": {}, "components": {"pulseCOMP": {"path": PATH, "sha256": sha,
        "build": target().catalog.build, "class": class, "inputs": ["CHOP"], "outputs": outputs, "interface": interface}}})
    .to_string()
}

fn usual() -> Value {
    json!({"Speed": told("ParFloat", json!(1.0)), "Depth": told("ParFloat", json!(0.5)), "Source": told("ParTOP", json!(""))})
}

fn learned(text: &str) -> Target {
    let contracts = ok(tdl::resolve::Contracts::parse(&read("schemas/contracts.json")));
    ok(ok(Custom::parse(text)).extend(target().clone())).with_contracts(&contracts)
}

fn at(
    text: &str,
    t: &Target,
    level: Level,
    rules: Vec<AssetRule>,
    files: &BTreeMap<String, String>,
    o: OptLevel,
) -> Res<tdl::compiler::Native> {
    let libs = BTreeMap::new();
    let policy = Policy { level, rules, assets: files };
    let budget = tdl::expand::Budget::default();
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: t, budget, strict: false }.native_with(
        &policy,
        ROOT,
        &Options { level: o, ..Options::default() },
    )
}

fn files(text: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(PATH.to_string(), text.to_string())])
}

fn graph(body: &str, t: &Target) -> Res<Graph> {
    let text = format!("(module t)\n(defpatch main []\n {body})");
    at(&text, t, Level::Open, vec![], &files("one"), OptLevel::O0).map(|n| n.graph)
}

/// The diagnostic of something that has to be refused.
fn refused<T>(r: Res<T>) -> Box<tdl::diag::Diagnostic> {
    match r {
        Ok(_) => panic!("was accepted"),
        Err(d) => d,
    }
}

#[test]
fn the_example_compiles_without_touchdesigner() {
    let t = learned(&list("one", "baseCOMP", &["CHOP"], usual()));
    let text = read("examples/tox/src/main.tdl");
    for level in [OptLevel::O0, OptLevel::O1] {
        let n = ok(at(&text, &t, Level::Open, vec![], &files("one"), level));
        assert!(n.graph.blockers.is_empty(), "{:?}", n.graph.blockers);
        let boxes: Vec<_> = n.graph.nodes.iter().filter(|n| n.params.contains_key(TOX)).collect();
        assert_eq!(
            boxes.iter().map(|n| (n.name.as_str(), n.class.as_str())).collect::<Vec<_>>(),
            [("slow", "pulseCOMP"), ("fast", "pulseCOMP")]
        );
        let Driver::Constant { value } = &boxes[0].params[TOX] else { panic!("no file") };
        let (path, sha) = Tox::read(value.as_str().unwrap()).unwrap();
        assert_eq!((path.as_str(), sha), (PATH, tdl::canon::sha256_hex(b"one")));
    }
    // The project that makes the component is an ordinary one.
    let part = ok(at(&read("examples/tox/part/src/main.tdl"), target(), Level::References, vec![], &BTreeMap::new(), OptLevel::O0));
    assert!(part.graph.blockers.is_empty(), "{:?}", part.graph.blockers);
}

#[test]
fn connectors_have_the_families_of_the_file() {
    let t = learned(&list("one", "containerCOMP", &["CHOP", "TOP"], usual()));
    let two = |end: &str| format!("(let [a (td/constantCHOP :id \"a\") b (td/pulseCOMP :id \"b\" :inputs [a]) c {end}] (outputs :v c))");
    ok(graph(&two("(td/nullCHOP :id \"c\" :inputs [b])"), &t));
    ok(graph(&two("(td/nullTOP :id \"c\" :inputs [(port b 1)])"), &t));
    assert_eq!(code(graph(&two("(td/mathCHOP :id \"c\" :inputs [(port b 1)])"), &t)), "E320");
    assert_eq!(code(graph(&two("(td/nullCHOP :id \"c\" :inputs [(port b 2)])"), &t)), "E320");
    // Code cannot read a connector; that needs an operator behind it.
    assert_eq!(code(graph(&two("(td/constantCHOP :id \"c\" :const0value (channel (port b 0) 0))"), &t)), "E210");
    let wrong = "(let [a (td/constantTOP :id \"a\") b (td/pulseCOMP :id \"b\" :inputs [a])] (outputs :v b))";
    assert_eq!(code(graph(wrong, &t)), "E320");
    let many = "(let [a (td/constantCHOP :id \"a\") b (td/pulseCOMP :id \"b\" :inputs [a a])] (outputs :v b))";
    assert_eq!(code(graph(many, &t)), "E320");
    // Through the border of a component that the program makes.
    let inside = "(let [a (td/constantCHOP :id \"a\") b (component (td/pulseCOMP :id \"p\" :inputs [a])) c (td/nullCHOP :id \"c\" :inputs [b])] (outputs :v c))";
    let g = ok(graph(inside, &t));
    assert!(g.nodes.iter().any(|n| n.class == "outCHOP") && g.nodes.iter().any(|n| n.class == "inCHOP"), "{:?}", g.nodes);
}

#[test]
fn parameters_are_checked_like_those_of_any_operator() {
    let t = learned(&list("one", "containerCOMP", &["CHOP"], usual()));
    let one = |p: &str| graph(&format!("(let [i (td/constantTOP :id \"i\") b (td/pulseCOMP :id \"b\" {p})] (outputs :v b :i i))"), &t);
    ok(one(":Speed 2.0 :w 300 :Source (ref i) :flags {:viewer true}"));
    assert_eq!(code(one(":Speed \"fast\"")), "E210");
    assert_eq!(code(one(":Sped 2.0")), "E302");
    assert_eq!(code(one(":Source i")), "E210");
    // It is a component of its class, also for parameters that take one.
    assert!(t.catalog.is_a("pulseCOMP", "containerCOMP") && t.catalog.is_a("pulseCOMP", "COMP"));
}

#[test]
fn the_inside_belongs_to_the_file() {
    let t = learned(&list("one", "containerCOMP", &["CHOP"], usual()));
    let e = refused(graph("(let [b (component :class pulseCOMP (td/constantCHOP :id \"x\"))] (outputs :v b))", &t));
    assert!(e.code == "E210" && e.message.contains("belongs to the file"), "{e:?}");
}

#[test]
fn a_policy_covers_files_with_components() {
    let t = learned(&list("one", "baseCOMP", &["CHOP"], usual()));
    let text = "(module t)\n(defpatch main []\n (let [b (td/pulseCOMP :id \"b\")] (outputs :v b)))";
    let rule = |sha: Option<String>| vec![AssetRule { path: PATH.into(), sha256: sha, includes: vec![] }];
    let go = |level, rules, file: &str| at(text, &t, level, rules, &files(file), OptLevel::O0);
    assert_eq!(code(go(Level::References, rule(None), "one")), "E610");
    assert_eq!(code(go(Level::Declared, vec![], "one")), "E610");
    ok(go(Level::Declared, rule(Some(tdl::canon::sha256_hex(b"one"))), "one"));
    assert_eq!(code(go(Level::Declared, rule(Some("0".repeat(64))), "one")), "E610");
    // Another file than the learned one.
    let e = refused(go(Level::Open, vec![], "two"));
    assert!(e.code == "E401" && e.fixes[0].message.contains("schema learn"), "{e:?}");
    // No file at all: the learned interface is enough to compile.
    let n = ok(at(text, &t, Level::Open, vec![], &BTreeMap::new(), OptLevel::O0));
    assert!(n.graph.unresolved.iter().any(|u| u.contains(PATH)), "{:?}", n.graph.unresolved);
}

#[test]
fn lists_from_other_versions_and_builds() {
    let e = refused(Custom::parse(&json!({"format": "tdl.custom/1", "build": target().catalog.build, "classes": {}}).to_string()));
    assert!(e.code == "E401" && e.fixes[0].message.contains("delete the list"), "{e:?}");
    let text = list("one", "baseCOMP", &["CHOP"], usual());
    let old = text.replace(&target().catalog.build, "2020.1");
    assert_eq!(code(ok(Custom::parse(&old)).extend(target().clone())), "E401");
    assert_eq!(code(ok(Custom::parse(&text.replace("pulseCOMP", "baseCOMP"))).extend(target().clone())), "E401");
    assert_eq!(code(ok(Custom::parse(&text.replace("\"baseCOMP\"", "\"noneCOMP\""))).extend(target().clone())), "E401");
    // Two files, and TouchDesigner is newer now: the first one can be learned again while the other one still waits.
    let mut two: Value = serde_json::from_str(&text).unwrap();
    let mut other = two["components"]["pulseCOMP"].clone();
    (other["path"], other["build"]) = (json!("parts/other.tox"), json!("2020.1"));
    two["components"]["otherCOMP"] = other;
    let two = ok(Custom::parse(&two.to_string()));
    ok(tdl::custom::check(&two, target()));
    let e = refused(two.extend(target().clone()));
    assert!(e.code == "E401" && e.fixes[0].message.contains("tdl schema learn parts/other.tox"), "{e:?}");
    assert_eq!([class_name(PATH), class_name("a/My Box-2.tox"), class_name("3d.TOX")], ["pulseCOMP", "MyBox2COMP", "x3dCOMP"]);
}

/// What stands on the host after this program was sent. The host is a model.
fn sent(g: &Graph, t: &Target) -> Snapshot {
    let empty = Snapshot::empty(ROOT, "p", "s", &t.catalog.build);
    let (none, yes) = (BTreeSet::new(), planned(g, &empty, t).approvals_required);
    let p = ok(plan(&Request { graph: g, live: &empty, target: t, deletes: &none, approvals: &yes }));
    ok(tdl::plan::apply_model(&empty, &p, t, &mut 0))
}

fn planned(g: &Graph, live: &Snapshot, t: &Target) -> tdl::plan::Plan {
    let none = BTreeSet::new();
    ok(plan(&Request { graph: g, live, target: t, deletes: &none, approvals: &none }))
}

#[test]
fn loading_and_replacing_ask_first() {
    let t = learned(&list("one", "baseCOMP", &["CHOP"], usual()));
    let body = |more: &str| format!("(let [b (td/pulseCOMP :id \"b\" :Speed 2.0){more}] (outputs :v b))");
    let g = ok(graph(&body(""), &t));
    let empty = Snapshot::empty(ROOT, "p", "s", &t.catalog.build);
    let load = |text: &str| format!("load:{PATH}#{}", tdl::canon::sha256_hex(text.as_bytes()));
    let none = BTreeSet::new();
    let p = ok(plan(&Request { graph: &g, live: &empty, target: &t, deletes: &none, approvals: &none }));
    assert_eq!(p.approvals_required, BTreeSet::from([load("one")]));
    // A second one from the same file is no new decision.
    let mut w = sent(&g, &t);
    let more = ok(graph(&body(" c (td/pulseCOMP :id \"c\")").replace(":v b", ":v b :w c"), &t));
    assert!(planned(&more, &w, &t).approvals_required.is_empty());
    // Another file for the same name.
    let o = w.objects.iter_mut().find(|o| o.name == "b").unwrap();
    o.interface = BTreeMap::from([
        (
            "Speed".to_string(),
            json!({"type": "ParFloat", "style": "Float", "moved": true, "used": [], "driver": {"mode": "constant", "value": 0.7}}),
        ),
        (
            "Depth".to_string(),
            json!({"type": "ParFloat", "style": "Float", "moved": true, "used": [], "driver": {"mode": "constant", "value": 0.7}}),
        ),
        (
            "Old".to_string(),
            json!({"type": "ParStr", "style": "Str", "moved": false, "driver": {"mode": "constant", "value": ""}, "used": ["/project1/x"]}),
        ),
        (
            "Quiet".to_string(),
            json!({"type": "ParStr", "style": "Str", "moved": false, "driver": {"mode": "constant", "value": ""}, "used": []}),
        ),
    ]);
    let mut params = usual();
    params["Depth"] = told("ParToggle", json!(false));
    let t2 = learned(&list("two", "baseCOMP", &["CHOP"], params));
    let text = format!("(module t)\n(defpatch main []\n {})", body(""));
    let g2 = ok(at(&text, &t2, Level::Open, vec![], &files("two"), OptLevel::O0)).graph;
    let p = planned(&g2, &w, &t2);
    let want = [load("two"), "state:main/b".into(), "reset:main/b#Depth".into(), "delete:main/b#Old".into()];
    assert_eq!(p.approvals_required, BTreeSet::from(want));
    assert_eq!((p.replaced(), p.operations.len()), (BTreeSet::from(["main/b".to_string()]), 1));
    assert!(p.notes.iter().any(|n| n.contains("parameters that go: Old, Quiet; parameters of another kind: Depth")), "{:?}", p.notes);
    // Something that a new component would not have.
    let o = w.objects.iter_mut().find(|o| o.name == "b").unwrap();
    o.opaque = json!({"custom_parameters": 1});
    assert_eq!(code(plan(&Request { graph: &g2, live: &w, target: &t2, deletes: &none, approvals: &none })), "E731");
}

#[test]
fn an_import_and_a_document_treat_it_as_one_operator() {
    let t = learned(&list("one", "baseCOMP", &["CHOP"], usual()));
    let g = ok(graph(
        "(let [a (td/constantCHOP :id \"a\") b (td/pulseCOMP :id \"b\" :inputs [a] :Speed 2.0) c (td/nullCHOP :id \"c\" :inputs [b])] (outputs :v c))",
        &t,
    ));
    let w = sent(&g, &t);
    let i = ok(tdl::import::import(&w, "again", "main", &t));
    assert!(i.source.contains("(td/pulseCOMP :id \"b\" :inputs [a] :Speed 2.0)"), "{}", i.source);
    let again = ok(at(&i.source, &t, Level::Open, vec![], &files("one"), OptLevel::O0)).graph;
    assert_eq!(again.all_fields(), g.all_fields());
    let e = refused(tdl::tdxn::snapshot_of(&g).and_then(|s| tdl::tdxn::export(&s, "test", target())));
    assert!(e.code == "E460" && e.message.contains(".tox"), "{e:?}");
}

#[test]
fn a_file_of_the_other_computer_needs_an_open_policy_and_a_yes() {
    let contracts = ok(tdl::resolve::Contracts::parse(&read("schemas/contracts.json")));
    let t = target().clone().with_contracts(&contracts);
    let go = |level, value: &str| {
        let text = format!("(module t)\n(defpatch main [] (let [b (td/baseCOMP :id \"b\" :externaltox {value})] (outputs :v b)))");
        at(&text, &t, level, vec![], &BTreeMap::new(), OptLevel::O0)
    };
    for level in [Level::Native, Level::References, Level::Declared] {
        let e = refused(go(level, "\"C:/any.tox\""));
        assert!(e.code == "E610" && e.fixes[0].message.contains("tdl schema learn"), "{e:?}");
        ok(go(level, "\"\""));
    }
    let g = ok(go(Level::Open, "\"C:/any.tox\"")).graph;
    let empty = Snapshot::empty(ROOT, "p", "s", &t.catalog.build);
    let p = planned(&g, &empty, &t);
    assert_eq!(p.approvals_required, BTreeSet::from(["load:C:/any.tox#unchecked".to_string()]));
    assert!(p.notes.iter().any(|n| n.contains("was not checked")), "{:?}", p.notes);
    // Whatever wrote the plan, a stricter project does not send it.
    let strict = tdl::plan::Plan { policy: "declared".into(), ..p };
    assert_eq!(code(tdl::plan::check_policy(&strict)), "E610");
}

#[test]
fn an_import_leaves_such_a_file_alone() {
    let contracts = ok(tdl::resolve::Contracts::parse(&read("schemas/contracts.json")));
    let t = target().clone().with_contracts(&contracts);
    let text = "(module t)\n(defpatch main [] (let [b (td/baseCOMP :id \"b\" :externaltox \"C:/any.tox\")] (outputs :v b)))";
    let w = sent(&ok(at(text, &t, Level::Open, vec![], &BTreeMap::new(), OptLevel::O0)).graph, &t);
    let i = ok(tdl::import::import(&w, "again", "main", &t));
    assert!(i.source.contains(":externaltox (keep-observed)") && !i.source.contains("any.tox"), "{}", i.source);
    assert!(i.report.iter().any(|l| l.starts_with("b.externaltox: TouchDesigner loads the file")), "{:?}", i.report);
    // The result compiles under the strictest policy and changes nothing.
    let g = ok(at(&i.source, &t, Level::Native, vec![], &BTreeMap::new(), OptLevel::O0)).graph;
    let p = planned(&g, &w, &t);
    assert!(p.operations.is_empty() && p.approvals_required.is_empty(), "{:?}", p.operations);
}

/// A learned operator calls every such parameter a reference, and its style says which kind.
#[test]
fn a_learned_reference_has_the_type_that_its_style_names() {
    let of = |style: &str| {
        let mut p = told("ParOP", json!(""));
        p["style"] = json!(style);
        p
    };
    let t = learned(&list("x", "baseCOMP", &["CHOP"], json!({"Images": of("TOPMulti"), "Any": of("OP"), "Odd": of("Newstyle")})));
    let r = |p: &str| t.reference("pulseCOMP", p).map(|r| (r.declared, r.several));
    use tdl::resolve::Fit;
    assert_eq!(
        (r("Images"), r("Any"), r("Odd")),
        (Some(("TOP".into(), Fit::Yes)), Some(("OP".into(), Fit::Open)), Some(("OP".into(), Fit::Open)))
    );
}
