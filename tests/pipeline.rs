//! What one compilation does, and that the shorter ways through it give what the long ones gave.
use crate::common::*;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeMap;
use tdl::compiler::{Job, Native};
use tdl::expand::{Budget, Sources};
use tdl::graph::{Driver, Graph, Node};
use tdl::lower::{Level, Policy};
use tdl::optimizer::{Metrics, OptLevel, Options, optimize_certified};
use tdl::validate::validate;

/// Shares an operator, combines two, folds a value away and leads wires into a component.
const TEXT: &str = r#"(module t)
(use lib :as lib)
(defpatch main [[x (Signal F32)] [y (Signal F32)]]
  (let [a (* (+ x y) 1.0) b (* (abs x) 2.0) c (* (abs x) 2.0) d (lib/twice (- a 0.0))
        k (component (let [m (td/constantCHOP :id "m" :const0value b)] m))]
    (outputs :b b :c c :d d :k k)))"#;
const LIB: &str = "(module lib)\n(defn twice [[v (Signal F32)]] (Signal F32) (* v 2.0))";

/// Counts how often a module is asked for.
#[derive(Default)]
struct Counted(Cell<usize>);

impl Sources for Counted {
    fn module(&self, name: &str) -> Option<(String, String)> {
        self.0.set(self.0.get() + 1);
        (name == "lib").then(|| ("lib.tdl".into(), LIB.into()))
    }
}

fn job<'a>(text: &'a str, sources: &'a dyn Sources, strict: bool) -> Job<'a> {
    Job { file: "t.tdl", text, sources, patch: "main", target: target(), budget: Budget::default(), strict }
}

fn build(o: &Options) -> (Native, usize) {
    let (sources, assets) = (Counted::default(), BTreeMap::new());
    let n = ok(job(TEXT, &sources, false).native_with(&Policy { level: Level::Open, rules: vec![], assets: &assets }, ROOT, o));
    (n, sources.0.get())
}

fn o1() -> Options {
    Options { level: OptLevel::O1, ..Default::default() }
}

#[test]
fn the_sources_are_compiled_once_at_every_level() {
    assert_eq!((build(&Options::default()).1, build(&o1()).1), (1, 1));
}

#[test]
fn the_report_compares_with_the_reference_build() {
    let (plain, _) = build(&Options::default());
    let (best, _) = build(&o1());
    let r = report(&best);
    // Borders of components are made after every optimization and count on neither side.
    let mut inner = plain.graph.clone();
    inner.nodes.retain(|n| !plain.graph.edges.contains(&n.id) && n.id != "main/k/@");
    let mut want = Metrics { values: plain.logical.program.bindings.len(), ..Default::default() };
    want.operators = Some(inner.nodes.len());
    assert_eq!((r.before.values, r.before.operators), (want.values, want.operators));
    assert!(r.before.links > r.after.links && r.after.values < r.before.values, "{:?} {:?}", r.before, r.after);
}

#[test]
fn without_a_baseline_only_its_numbers_are_missing() {
    let (full, _) = build(&o1());
    let (short, _) = build(&Options { skip_baseline: true, ..o1() });
    assert_eq!((&short.graph, &short.origins), (&full.graph, &full.origins));
    let (mut a, b) = (json!(report(&full)), json!(report(&short)));
    // Absent and not zero, so nobody can take it for a size.
    for k in ["operators", "links"] {
        assert!(a["before"].as_object_mut().unwrap().remove(k).is_some_and(|v| v != 0));
    }
    assert_eq!(a, b);
}

#[test]
fn the_certificate_belongs_to_the_optimized_program() {
    let (n, _) = build(&o1());
    let c = ok(validate(&n.logical.program, target(), false));
    assert_eq!((&n.logical.certificate.ranks, &n.logical.certificate.unresolved), (&c.ranks, &c.unresolved));
    assert!(c.ranks.len() < report(&n).before.values);
}

#[test]
fn strict_mode_refuses_an_optimized_program_with_unknown_facts() {
    let text = "(module t) (defpatch main [] (outputs :v (td/levelTOP :id \"l\" :inputs [(external \"cam\" TOP)])))";
    let none = BTreeMap::new();
    let p = ok(job(text, &none, false).logical()).program;
    let (r, c) = ok(optimize_certified(&mut p.clone(), target(), &o1(), false));
    assert!(r.converged && c.unresolved.len() == 1, "{c:?}");
    for level in [OptLevel::O0, OptLevel::O1] {
        let o = Options { level, ..Default::default() };
        let late = optimize_certified(&mut p.clone(), target(), &o, true).err().unwrap();
        assert_eq!((&late.code, &late.message), (&"W312".to_string(), &format!("strict mode: {}", c.unresolved[0])));
        assert_eq!(job(text, &none, true).logical_with(&o).err().unwrap().message, late.message);
    }
}

#[test]
fn check_describes_the_program_of_its_level() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("tdl.toml"),
        "[project]\nid = \"p\"\nmain = \"t.tdl\"\nmodules = [\".\"]\n[target.stage]\nroot = \"/project1/box\"\n",
    )
    .unwrap();
    std::fs::write(d.path().join("t.tdl"), TEXT).unwrap();
    std::fs::write(d.path().join("lib.tdl"), LIB).unwrap();
    let schemas = root().join("schemas");
    let check = |level: &str| {
        let (code, text) = run_tdl(d.path(), &["--schemas", schemas.to_str().unwrap(), "--opt-level", level, "check"]);
        assert_eq!(code, 0, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let (plain, best) = (check("O0"), check("O1"));
    let values = |o: &Options| json!(build(o).0.logical.program.bindings.len());
    assert_eq!((&plain["bindings"], &best["bindings"]), (&values(&Options::default()), &values(&o1())));
    assert_ne!(plain["bindings"], best["bindings"]);
    assert_eq!(best["states"], plain["states"]);
    // The level and its rules are an input. Everything else is the same.
    assert_eq!(
        (&plain["inputs"]["optimizer"], &best["inputs"]["optimizer"]),
        (&json!("O0"), &json!(tdl::optimizer::ruleset(OptLevel::O1)))
    );
    let others = |v: &Value| v["inputs"].as_object().unwrap().iter().filter(|x| x.0 != "optimizer").map(|x| json!(x)).collect::<Vec<_>>();
    assert_eq!(others(&best), others(&plain));
}

/// Every key that any operator has, and keys that only look like one.
fn keys(g: &Graph) -> Vec<String> {
    let mut all: Vec<String> = g.nodes.iter().flat_map(|n| g.fields(n).into_keys()).collect();
    all.extend(g.nodes.iter().flat_map(|n| n.params.keys()).flat_map(|k| [k.clone(), format!("par.{k}.x"), format!("in.{k}")]));
    let near =
        ["", ".", "in", "in.", "in.00", "in.+0", "in.-1", "in.0.0", "in.99", "par", "par.", "class.x", "names", "content.", "inputs", "id"];
    all.extend(near.map(String::from));
    all.sort();
    all.dedup();
    all
}

#[test]
fn has_field_agrees_with_fields() {
    let mut g = build(&o1()).0.graph;
    let first: Node = g.nodes.iter().find(|n| !n.params.is_empty()).unwrap().clone();
    let odd = Node {
        params: BTreeMap::from([
            ("kept".into(), Driver::KeepObserved),
            ("reset".into(), Driver::ResetToDefault),
            ("set".into(), Driver::Constant { value: Value::Null }),
            ("a.b".into(), Driver::Expression { expr: "1".into(), reads: vec![], values: Default::default(), source: "td-expr".into() }),
        ]),
        inputs: vec![None; 11],
        content: Some(tdl::graph::Content { text: String::new(), asset: None, sha256: String::new() }),
        ..first
    };
    g.nodes.push(odd);
    let all = keys(&g);
    assert!(all.len() > 40);
    let mut found = 0;
    for n in &g.nodes {
        let fields = g.fields(n);
        for k in &all {
            assert_eq!(g.has_field(n, k), fields.contains_key(k), "{}#{k}", n.id);
            found += usize::from(fields.contains_key(k));
        }
        assert_eq!(all.iter().filter(|k| fields.contains_key(*k)).count(), fields.len());
    }
    assert!(found > g.nodes.len() * 2);
}

#[test]
fn physical_follows_combined_operators_and_knows_what_is_there() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)]]\n  (outputs :r (* (abs x) 2.0)))";
    let none = BTreeMap::new();
    let policy = Policy { level: Level::Open, rules: vec![], assets: &none };
    let build = |o: &Options| ok(job(text, &none, false).native_with(&policy, ROOT, o)).graph;
    let (plain, best) = (build(&Options::default()), build(&o1()));
    let fused = &best.optimized.as_ref().unwrap().fused;
    assert!(!fused.is_empty());
    for (id, fields) in fused {
        for (key, place) in fields {
            assert_eq!(best.physical(place), Some((id.clone(), key.clone())));
            assert!(plain.has_field(plain.node(&place.0).unwrap(), &place.1), "{place:?}");
        }
    }
    let at = |id: &str, key: &str| best.physical(&(id.into(), key.into()));
    let id = fused.keys().next().unwrap();
    assert_eq!(at(id, "class"), Some((id.clone(), "class".into())));
    assert_eq!((at(id, "content"), at(id, "in.7"), at("main/nothing", "class")), (None, None, None));
}
