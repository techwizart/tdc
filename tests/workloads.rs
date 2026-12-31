//! The seven library workloads of Appendix A, compared with an oracle written in plain Rust.
//! Everything here is evidence about the compiler and its model, not about TouchDesigner.
use crate::common::*;
use std::collections::BTreeMap;
use tdl::compiler::{Job, Logical, Native};
use tdl::diag::Res;
use tdl::expand::Budget;
use tdl::graph::{Driver, Graph};
use tdl::ir::{Atom, Out, PVal, Program, Rhs};
use tdl::lower::{Level, Policy};
use tdl::scalar::Lit;
use tdl::sim::{Frame, Sim, Val};

const DT: f64 = 1.0 / 60.0;

fn job<T>(text: &str, strict: bool, f: impl FnOnce(&Job) -> T) -> T {
    let libs: BTreeMap<String, String> =
        ["forms", "workloads"].iter().map(|m| (format!("tdl.{m}"), read(&format!("stdlib/tdl/{m}.tdl")))).collect();
    f(&Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict })
}

fn logical(text: &str) -> Res<Logical> {
    job(text, false, |j| j.logical())
}

fn native(text: &str) -> Res<Native> {
    let assets = BTreeMap::new();
    job(text, false, |j| j.native(&Policy { level: Level::Native, rules: vec![], assets: &assets }, ROOT))
}

fn source(params: &str, body: &str) -> String {
    format!("(module t)\n(use tdl.workloads :as w)\n(defpatch main [{params}] {body})")
}

/// A patch with the single output `v`, so that `main/v/` is the instance prefix.
fn exported(params: &str, call: &str) -> String {
    source(params, &format!("(outputs :v (separate-ports {call}))"))
}

/// Expected or observed value of one parameter.
#[derive(Clone, Debug, PartialEq)]
enum P {
    Text(String),
    Flag(bool),
    Num(f32),
    Op(String),
}

fn text(s: &str) -> P {
    P::Text(s.into())
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    id: String,
    class: String,
    wires: Vec<String>,
    params: BTreeMap<String, P>,
}

fn node(id: String, class: &str, wires: Vec<String>, params: Vec<(&str, P)>) -> Node {
    Node { id, class: class.into(), wires, params: params.into_iter().map(|(k, v)| (k.to_string(), v)).collect() }
}

/// Oracle form of one escaped path segment.
fn seg(s: &str) -> String {
    s.replace('%', "%25").replace('/', "%2F").replace(':', "%3A").replace('@', "%40")
}

fn id(group: &str, key: &str) -> String {
    format!("{group}/{}", seg(key))
}

/// Operator that supplies the image called `name`. Image names are free text, operator paths are not.
fn host(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { format!("_{:x}", c as u32) }).collect()
}

fn ext(path: &str) -> String {
    format!("external:{}", seg(path))
}

fn local(path: &str) -> String {
    path.strip_prefix("main/v/").unwrap_or(path).to_string()
}

fn literal(l: &Lit) -> P {
    match l {
        Lit::Str(s) => text(s),
        Lit::Bool(b) => P::Flag(*b),
        l => P::Num(l.f64().expect("number") as f32),
    }
}

/// Native operators of a program in evaluation order. Dynamic parameters are read from `frame`.
fn operators(p: &Program, frame: &Frame) -> Vec<Node> {
    let mut out = vec![];
    for b in &p.bindings {
        let Rhs::Native(n) = &b.rhs else { continue };
        let wires = n
            .inputs
            .iter()
            .map(|w| w.as_ref().expect("no empty slots"))
            .map(|w| (assert_eq!(w.out, 0), local(&p.path(w.node))).1)
            .collect();
        let params = n.params.iter().map(|(k, v, _)| {
            let v = match v {
                PVal::Set(Atom::Lit(l, _)) => literal(l),
                PVal::Set(Atom::Val(v)) => P::Num(frame.values[&p.path(*v)].f32().unwrap_or_else(|| panic!("{k} has no sample"))),
                PVal::Ref(v) => P::Op(local(&p.path(*v))),
                other => panic!("unexpected driver {other:?}"),
            };
            (k.clone(), v)
        });
        out.push(Node { id: local(&b.path), class: n.class.clone(), wires, params: params.collect() });
    }
    out
}

fn result_order(p: &Program) -> Vec<String> {
    match &p.outputs[0].1 {
        Out::Ports(v) => v.iter().map(|v| local(&p.path(*v))).collect(),
        o => panic!("unexpected output {o:?}"),
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

#[track_caller]
fn same(got: &[Node], want: &[Node]) {
    let ids = |v: &[Node]| v.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(got), ids(want));
    for (g, w) in got.iter().zip(want) {
        assert_eq!((&g.class, &g.wires), (&w.class, &w.wires), "{}", w.id);
        assert_eq!(g.params.keys().collect::<Vec<_>>(), w.params.keys().collect::<Vec<_>>(), "{}", w.id);
        for (k, v) in &w.params {
            let equal = match (&g.params[k], v) {
                (P::Num(a), P::Num(b)) => close(*a, *b),
                (a, b) => a == b,
            };
            assert!(equal, "{}.{k}: {:?}, expected {v:?}", w.id, g.params[k]);
        }
    }
}

fn samples(kv: &[(String, f32)]) -> BTreeMap<String, Lit> {
    kv.iter().map(|(k, v)| (k.clone(), Lit::F32(*v))).collect()
}

/// Compares the logical program of a workload, sampled for one frame, with the oracle.
#[track_caller]
fn model(params: &str, call: &str, inputs: &[(String, f32)], want: &[Node], order: &[String]) -> Frame {
    let p = ok(logical(&exported(params, call))).program;
    let frame = ok(ok(Sim::new(&p, target())).step(&samples(inputs), None, DT));
    same(&operators(&p, &frame), want);
    assert_eq!(result_order(&p), order);
    frame
}

/// Like `model`, and compares the lowered graph too.
#[track_caller]
fn check(params: &str, call: &str, inputs: &[(String, f32)], want: &[Node], order: &[String]) -> Graph {
    model(params, call, inputs, want, order);
    let g = ok(native(&exported(params, call))).graph;
    assert!(g.blockers.is_empty(), "{:?}", g.blockers);
    lowered(&g, want);
    // A bare list has no export strategy. The native step says so instead of guessing one.
    let bare = ok(native(&source(params, &format!("(outputs :v {call})")))).graph;
    assert_eq!(bare.blockers.iter().map(|b| b.code.as_str()).collect::<Vec<_>>(), ["E460"]);
    assert!(bare.require_applicable().is_err());
    g
}

/// The native graph keeps external paths unescaped, because they are not logical identifiers.
fn outside(src: &str) -> String {
    src.strip_prefix("external:").map_or_else(|| local(src), ext)
}

/// Every expected operator exists natively with the same class, wires and drivers.
#[track_caller]
fn lowered(g: &Graph, want: &[Node]) {
    for w in want {
        let n = g.node(&format!("main/v/{}", w.id)).unwrap_or_else(|| panic!("no native {}", w.id));
        let wires: Vec<String> = n.inputs.iter().map(|x| outside(&x.as_ref().expect("wired").src)).collect();
        assert_eq!((&n.class, &wires), (&w.class, &w.wires), "{}", w.id);
        assert_eq!(n.params.keys().collect::<Vec<_>>(), w.params.keys().collect::<Vec<_>>(), "{}", w.id);
        for (k, v) in &w.params {
            match (&n.params[k], v) {
                (Driver::Reference { target }, P::Op(x)) => assert_eq!(outside(target), *x),
                (Driver::Constant { value }, P::Text(x)) => assert_eq!(value, x),
                (Driver::Constant { value }, P::Flag(x)) => assert_eq!(value, x),
                (Driver::Constant { value }, P::Num(x)) => assert!(close(value.as_f64().expect("number") as f32, *x), "{}.{k}", w.id),
                // The value of a dynamic parameter is checked in the logical model only.
                (Driver::Export { source, channel: 0 }, P::Num(_)) => {
                    assert!(g.node(source).is_some(), "{source}");
                    let note = format!("{}: exporting a channel to `{k}` is not confirmed on a host", n.id);
                    assert!(g.unresolved.contains(&note), "{:?}", g.unresolved);
                }
                (d, v) => panic!("{}.{k}: {d:?}, expected {v:?}", w.id),
            }
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
    fn num(&mut self) -> f32 {
        (self.next(81) as f32 - 40.0) / 10.0
    }
    /// Unique by index. Some keys contain path separators and other awkward characters.
    fn key(&mut self, i: usize) -> String {
        format!("{}{i}", ["k", "a/", "x:", "50%", "at@", "with space ", "é", "quote\""][self.next(8)])
    }
}

const SIZES: [usize; 6] = [0, 1, 2, 3, 8, 40];

#[derive(Clone, Debug)]
struct Field {
    key: String,
    kind: &'static str,
    lo: f32,
    hi: f32,
    init: f32,
    enabled: bool,
    tags: Vec<String>,
}

fn quoted(s: &str) -> String {
    tdl::syntax::quote(s)
}

fn list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join("\n "))
}

fn field_text(f: &Field) -> String {
    let tags = list(f.tags.iter().map(|t| quoted(t)));
    format!(
        "{{:key {} :kind :{} :lo {:?} :hi {:?} :init {:?} :enabled {} :tags {tags}}}",
        quoted(&f.key),
        f.kind,
        f.lo,
        f.hi,
        f.init,
        f.enabled
    )
}

fn fields_text(v: &[Field]) -> String {
    list(v.iter().map(field_text))
}

fn random_fields(r: &mut Rng, n: usize) -> Vec<Field> {
    (0..n)
        .map(|i| {
            let kind = ["float", "int", "bool", "menu", "string"][r.next(5)];
            // Bounds of a menu are noise that the library must ignore.
            let tags = if kind == "menu" { (0..=r.next(5)).map(|t| format!("tag{t}")).collect() } else { vec![] };
            Field { key: r.key(i), kind, lo: r.num(), hi: r.num(), init: r.num(), enabled: r.next(4) > 0, tags }
        })
        .collect()
}

fn active(v: &[Field]) -> Vec<&Field> {
    let mut out = vec![];
    for f in v {
        if f.enabled && f.kind != "string" {
            out.push(f);
        }
    }
    out
}

fn want_controls(v: &[Field]) -> Vec<Node> {
    let mut out = vec![];
    for f in active(v) {
        let label = ("label", text(&f.key));
        out.push(if f.kind == "bool" {
            node(id("ui", &f.key), "buttonCOMP", vec![], vec![label, ("value0", P::Flag(f.init != 0.0))])
        } else {
            let (lo, hi) = if f.kind == "menu" { (0.0, f.tags.len() as f32 - 1.0) } else { (f.lo, f.hi) };
            let range = [("valuerange0l", P::Num(lo)), ("valuerange0h", P::Num(hi))];
            node(id("ui", &f.key), "sliderCOMP", vec![], [label, ("value0", P::Num(f.init))].into_iter().chain(range).collect())
        });
    }
    out
}

fn ids(v: &[Node]) -> Vec<String> {
    v.iter().map(|n| n.id.clone()).collect()
}

#[test]
fn controls_match_the_oracle() {
    let mut r = Rng(1);
    for n in SIZES {
        for _ in 0..4 {
            let f = random_fields(&mut r, n);
            let want = want_controls(&f);
            check("", &format!("(w/controls {})", fields_text(&f)), &[], &want, &ids(&want));
        }
    }
}

#[test]
fn controls_edge_cases() {
    let f = |key: &str, kind, enabled, tags: &[&str]| Field {
        key: key.into(),
        kind,
        lo: -7.0,
        hi: 9.0,
        init: 1.0,
        enabled,
        tags: tags.iter().map(|t| t.to_string()).collect(),
    };
    let v = [
        f("one", "menu", true, &["only"]),
        f("off", "float", false, &[]),
        f("s", "string", true, &[]),
        f("three", "menu", true, &["a", "b", "c"]),
        f("b", "bool", true, &[]),
    ];
    let g = check(
        "",
        &format!("(w/controls {})", fields_text(&v)),
        &[],
        &want_controls(&v),
        &["ui/one".into(), "ui/three".into(), "ui/b".into()],
    );
    assert_eq!(g.nodes.len(), 3, "disabled and string fields leave nothing behind");
    for (key, hi) in [("one", 0.0), ("three", 2.0)] {
        let p = &g.node(&format!("main/v/ui/{key}")).unwrap().params;
        assert_eq!(p["valuerange0l"], Driver::Constant { value: 0.0.into() });
        assert_eq!(p["valuerange0h"], Driver::Constant { value: hi.into() });
    }
    // An excluded field does not reserve its key.
    let v = [f("k", "float", false, &[]), f("k", "string", true, &[]), f("k", "int", true, &[])];
    check("", &format!("(w/controls {})", fields_text(&v)), &[], &want_controls(&v), &["ui/k".into()]);
    // Panel components have no sampled value; the simulator reports that.
    let p = ok(logical(&exported("", &format!("(w/controls {})", fields_text(&v))))).program;
    let frame = ok(ok(Sim::new(&p, target())).step(&BTreeMap::new(), None, DT));
    assert_eq!(frame.unsupported, ["v:main/v/ui/k: sliderCOMP has no modeled semantics"]);
}

/// A chain of constants, math operators and probes, bound in a `let`.
fn random_graph(r: &mut Rng, n: usize) -> (String, Vec<(String, &'static str)>) {
    let mut binds = String::new();
    let mut nodes: Vec<(String, &'static str)> = vec![];
    for i in 0..n {
        let key = r.key(i);
        let chop = (0..i).rev().find(|j| nodes[*j].1 != "infoCHOP");
        let (class, args) = match (r.next(3), chop) {
            (1, Some(j)) => ("mathCHOP", format!(":inputs [n{j}] :gain {:?}", r.num())),
            (2, Some(j)) => ("infoCHOP", format!(":op (ref n{j}) :passive false")),
            _ => ("constantCHOP", format!(":const0value {:?}", r.num())),
        };
        binds += &format!("n{i} (td/{class} :id {} {args})\n", quoted(&key));
        nodes.push((key, class));
    }
    (binds, nodes)
}

#[test]
fn profile_appends_probes_and_keeps_the_originals() {
    let mut r = Rng(2);
    for n in SIZES {
        for _ in 0..4 {
            let (binds, nodes) = random_graph(&mut r, n);
            let members = list((0..n).map(|i| format!("n{i}")));
            let wrap = |v: &str| source("", &format!("(let [{binds}] (outputs :v (separate-ports {v})))"));
            let empty = "(w/controls [])";
            let (before, after) = (wrap(if n == 0 { empty } else { &members }), wrap(&format!("(w/profile {members})")));
            let original = |k: &str| format!("main/{}", seg(k));
            let probes: Vec<Node> = nodes
                .iter()
                .filter(|x| x.1 != "infoCHOP")
                .map(|(k, _)| node(id("prof", k), "infoCHOP", vec![], vec![("op", P::Op(original(k))), ("passive", P::Flag(true))]))
                .collect();
            let (p, q) = (ok(logical(&before)).program, ok(logical(&after)).program);
            let (old, new) = (p.canonical()["bindings"].as_array().unwrap().clone(), q.canonical()["bindings"].as_array().unwrap().clone());
            assert_eq!(old.len(), n);
            assert_eq!(new[..n], old[..], "originals are unchanged and come first");
            assert_eq!(new.len(), n + probes.len());
            let frame = ok(ok(Sim::new(&q, target())).step(&BTreeMap::new(), None, DT));
            same(&operators(&q, &frame)[n..], &probes);
            assert_eq!(result_order(&q), nodes.iter().map(|x| original(&x.0)).chain(ids(&probes)).collect::<Vec<_>>());
            let (g, h) = (ok(native(&before)).graph, ok(native(&after)).graph);
            assert_eq!(h.nodes[..n], g.nodes[..]);
            lowered(&h, &probes);
        }
    }
}

#[test]
fn profile_composes_and_reports_ambiguous_ids() {
    let base = "a (td/constantCHOP :id \"a\" :const0value 1.0)";
    // Probes of an instrumented graph are not probed again.
    let p = ok(logical(&source("", &format!("(let [{base} once (w/profile [a])] (outputs :v (w/profile once)))")))).program;
    assert_eq!(p.bindings.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["main/a", "main/once/prof/a", "main/v/prof/a"]);
    for (params, body, want) in [
        // The probe id is the last segment of the original id.
        (
            "",
            format!(
                "(let [{base} x (w/controls [{{:key \"a\" :kind :bool :lo 0 :hi 1 :init 0 :enabled true :tags []}}])] (outputs :v (w/profile (concat x [a]))))"
            ),
            "E223",
        ),
        ("", format!("(let [{base}] (outputs :v (w/profile [(td/nullCHOP :inputs [a])])))"), "E223"),
        ("[a CHOP]", "(outputs :v (w/profile [a]))".to_string(), "E210"),
    ] {
        assert_eq!(code(logical(&source(params, &body))), want, "{body}");
    }
}

fn images(side: &str, names: &[String]) -> String {
    list(names.iter().map(|n| format!("{{:name {} :top (external {} TOP)}}", quoted(n), quoted(&format!("{side}{}", host(n))))))
}

fn names(r: &mut Rng, n: usize) -> Vec<String> {
    (0..n).map(|i| r.key(i)).collect()
}

fn want_trails(names: &[String], decay: f32) -> Vec<Node> {
    let k = decay.clamp(0.0, 1.0);
    let mut out = vec![];
    for n in names {
        out.push(node(id("feedback", n), "feedbackTOP", vec![ext(&host(n))], vec![("top", P::Op(id("trail", n)))]));
        out.push(node(id("trail", n), "crossTOP", vec![ext(&host(n)), id("feedback", n)], vec![("cross", P::Num(k))]));
    }
    out
}

#[test]
fn trails_match_the_oracle() {
    let mut r = Rng(3);
    for n in SIZES {
        let v = names(&mut r, n);
        let order: Vec<String> = v.iter().map(|n| id("trail", n)).collect();
        let mut inputs: Vec<(String, f32)> = v.iter().map(|n| (host(n), 0.5)).collect();
        for decay in [-0.5, 0.0, 0.85, 1.0, 1.5] {
            // A static decay leaves exactly two operators per image.
            let want = want_trails(&v, decay);
            let g = check("", &format!("(w/trails {} {decay:?})", images("", &v)), &inputs, &want, &order);
            assert_eq!(g.nodes.len(), 2 * n);
            inputs.push(("decay".into(), decay));
            let live = format!("(w/trails {} decay)", images("", &v));
            model("[decay (Signal F32)]", &live, &inputs, &want, &order);
            if decay == 0.85 {
                check("[decay (Signal F32)]", &live, &inputs, &want, &order);
            }
            inputs.pop();
        }
    }
}

#[test]
fn trails_follow_the_recurrence_in_any_evaluation_order() {
    let v: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let p = ok(logical(&exported("[decay (Signal F32)]", &format!("(w/trails {} decay)", images("", &v))))).program;
    let keys: [fn(usize) -> u64; 4] =
        [|i| i as u64, |i| u64::MAX - i as u64, |i| (i as u64).wrapping_mul(0x9E3779B97F4A7C15), |i| (i % 2) as u64];
    let mut runs: Vec<Vec<f32>> = vec![];
    for key in keys {
        let mut s = ok(Sim::new(&p, target()));
        ok(s.permute(key));
        let mut y = [0f64; 3];
        let mut run = vec![];
        for t in 0..12 {
            // The decay changes every frame and leaves its range on some of them.
            let decay = [0.5, 0.9, -1.0, 0.25, 2.0, 0.75][t % 6];
            let x = [1.0 - t as f32 * 0.1, if t == 0 { 1.0 } else { 0.0 }, (t as f32 * 1.7).sin()];
            let mut inputs: Vec<(String, f32)> = v.iter().cloned().zip(x).collect();
            inputs.push(("decay".into(), decay));
            let f = ok(s.step(&samples(&inputs), None, DT));
            assert!(f.unsupported.is_empty(), "{:?}", f.unsupported);
            let k = (decay as f64).clamp(0.0, 1.0);
            for ((name, x), y) in v.iter().zip(x).zip(&mut y) {
                *y = x as f64 * (1.0 - k) + *y * k;
                let got = f.values[&format!("main/v/trail/{name}")].f32().unwrap();
                assert!((got as f64 - *y).abs() < 1e-6, "frame {t}, {name}: {got} != {y}");
                run.push(got);
            }
        }
        runs.push(run);
    }
    assert!(runs.iter().all(|r| *r == runs[0]));
}

fn ports(names: &[String]) -> (String, String) {
    let params = (0..names.len()).map(|i| format!("[s{i} (Signal F32)]")).collect::<Vec<_>>().join(" ");
    (
        params,
        list(
            names.iter().enumerate().map(|(i, n)| format!("{{:name {} :top (external {} TOP) :signal s{i}}}", quoted(n), quoted(&host(n)))),
        ),
    )
}

#[test]
fn bank_matches_the_oracle_and_normalizes_by_absolute_values() {
    let mut r = Rng(4);
    for n in SIZES.into_iter().skip(1) {
        let v = names(&mut r, n);
        let (params, text_ports) = ports(&v);
        let mut levels: Vec<Vec<f32>> = (0..4).map(|_| (0..n).map(|_| r.num()).collect()).collect();
        levels.push(vec![0.0; n]);
        levels.push(vec![0.5 / n as f32; n]);
        levels.push((0..n).map(|i| if i % 2 == 0 { 2.0 } else { -2.0 }).collect());
        let mut last = Default::default();
        for x in levels {
            let mut total = 0f32;
            for s in &x {
                total += s.abs();
            }
            let gain = 1.0 / if total > 1.0 { total } else { 1.0 };
            let mut want: Vec<Node> =
                v.iter().map(|n| node(id("bank", n), "levelTOP", vec![ext(&host(n))], vec![("brightness1", P::Num(gain))])).collect();
            want.push(node("mix".into(), "compositeTOP", ids(&want), vec![("operand", text("add"))]));
            let mut inputs: Vec<(String, f32)> = v.iter().map(|n| host(n)).zip(x.iter().copied()).collect();
            inputs.extend(x.iter().enumerate().map(|(i, s)| (format!("s{i}"), *s)));
            let call = format!("(w/bank {text_ports})");
            let f = model(&params, &call, &inputs, &want, &ids(&want));
            let mix = f.values["main/v/mix"].f32().unwrap();
            let sum: f32 = x.iter().map(|s| s * gain).sum();
            assert!((mix - sum).abs() < 1e-5 && mix.abs() <= 1.0 + 1e-5, "{mix} {sum}");
            last = (call, inputs, want);
        }
        // The lowered graph does not depend on the samples.
        let (call, inputs, want): (String, Vec<(String, f32)>, Vec<Node>) = last;
        check(&params, &call, &inputs, &want, &ids(&want));
    }
}

#[test]
fn transition_pairs_by_name_and_smooths_the_progress() {
    let mut r = Rng(5);
    for n in SIZES {
        let left = names(&mut r, n);
        let reversed: Vec<String> = left.iter().rev().cloned().collect();
        let mut rotated = left.clone();
        rotated.rotate_left(n / 2);
        for right in [&left, &reversed, &rotated] {
            for progress in [-1.0, 0.0, 0.25, 0.5, 0.9, 1.0, 3.0f32] {
                let t = (progress as f64).clamp(0.0, 1.0);
                let amount = (3.0 * t.powi(2) - 2.0 * t.powi(3)) as f32;
                let want: Vec<Node> = left
                    .iter()
                    .map(|n| {
                        node(
                            id("fade", n),
                            "crossTOP",
                            vec![ext(&format!("a/{}", host(n))), ext(&format!("b/{}", host(n)))],
                            vec![("cross", P::Num(amount))],
                        )
                    })
                    .collect();
                let (a, b) = (images("a/", &left), images("b/", right));
                let (fixed, live) = (format!("(w/transition {a} {b} {progress:?})"), format!("(w/transition {a} {b} t)"));
                let (t, input) = ("[t (Signal F32)]", [("t".to_string(), progress)]);
                model("", &fixed, &[], &want, &ids(&want));
                model(t, &live, &input, &want, &ids(&want));
                if progress == 0.25 {
                    assert_eq!(check("", &fixed, &[], &want, &ids(&want)).nodes.len(), n);
                    check(t, &live, &input, &want, &ids(&want));
                }
            }
        }
    }
}

#[test]
fn transition_blends_the_named_images() {
    let v: Vec<String> = ["x", "y"].map(String::from).to_vec();
    let w: Vec<String> = ["y", "x"].map(String::from).to_vec();
    let p = ok(logical(&exported("[t (Signal F32)]", &format!("(w/transition {} {} t)", images("a/", &v), images("b/", &w))))).program;
    let inputs = samples(&[("a/x".into(), 1.0), ("b/x".into(), 3.0), ("a/y".into(), 10.0), ("b/y".into(), 30.0), ("t".into(), 0.5)]);
    let f = ok(ok(Sim::new(&p, target())).step(&inputs, None, DT));
    let out: Vec<Option<f32>> = f.outputs.iter().map(|o| Val::f32(&o.1)).collect();
    assert_eq!(out, [Some(2.0), Some(20.0)]);
}

#[test]
fn mapping_numbers_only_the_included_fields() {
    let mut r = Rng(6);
    for n in SIZES {
        for prefix in ["/show", "", "a b"] {
            let f = random_fields(&mut r, n);
            let mut want = vec![];
            for (i, f) in active(&f).into_iter().enumerate() {
                want.push(node(id("midi", &f.key), "midiinCHOP", vec![], vec![("id", text(&(i + 1).to_string()))]));
                want.push(node(id("osc", &f.key), "oscinCHOP", vec![], vec![("oscaddressscope", text(&format!("{prefix}/{}", f.key)))]));
            }
            let g = check("", &format!("(w/mapping {} {})", fields_text(&f), quoted(prefix)), &[], &want, &ids(&want));
            assert_eq!(g.nodes.len(), want.len());
        }
    }
}

#[test]
fn project_connects_by_references_only() {
    let mut r = Rng(7);
    for n in SIZES {
        let views: Vec<(String, [f32; 3])> = (0..n).map(|i| (r.key(i), [r.num(), r.num(), r.num()])).collect();
        let mut want = vec![];
        for (v, [x, y, zoom]) in &views {
            want.push(node(id("cam", v), "cameraCOMP", vec![], vec![("tx", P::Num(*x)), ("ty", P::Num(*y)), ("tz", P::Num(*zoom))]));
            want.push(node(
                id("render", v),
                "renderTOP",
                vec![],
                vec![("camera", P::Op(id("cam", v))), ("geometry", P::Op(ext("stage/geo")))],
            ));
            want.push(node(id("win", v), "windowCOMP", vec![], vec![("winop", P::Op(id("render", v)))]));
        }
        let literal = list(views.iter().map(|(v, [x, y, z])| format!("{{:id {} :x {x:?} :y {y:?} :zoom {z:?}}}", quoted(v))));
        let g = check("", &format!("(w/project \"stage/geo\" {literal})"), &[], &want, &ids(&want));
        assert_eq!(g.nodes.len(), 3 * n);
        assert_eq!(g.externals.get("stage/geo").map(String::as_str), Some("COMP"));
        // The same views with positions that change every frame.
        let params = (0..n).map(|i| format!("[x{i} (Signal F32)]")).collect::<Vec<_>>().join(" ");
        let live = list(views.iter().enumerate().map(|(i, (v, [_, y, z]))| format!("{{:id {} :x x{i} :y {y:?} :zoom {z:?}}}", quoted(v))));
        let inputs: Vec<(String, f32)> = views.iter().enumerate().map(|(i, v)| (format!("x{i}"), v.1[0])).collect();
        check(&params, &format!("(w/project \"stage/geo\" {live})"), &inputs, &want, &ids(&want));
    }
}

#[test]
fn ambiguous_collections_are_rejected() {
    let field = |k: &str| format!("{{:key \"{k}\" :kind :float :lo 0 :hi 1 :init 0 :enabled true :tags []}}");
    let img = |v: &[&str]| images("", &v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let twice = format!("[{} {}]", field("k"), field("k"));
    for (call, want, message) in [
        (format!("(w/controls {twice})"), "E223", "main/v/ui/k"),
        (format!("(w/mapping {twice} \"p\")"), "E223", "main/v/midi/k"),
        (format!("(w/trails {} 0.5)", img(&["a", "a"])), "E223", "main/v/feedback/a"),
        ("(w/bank [])".into(), "E313", "at least one port"),
        (
            "(w/bank [{:name \"a\" :top (external \"a\" TOP) :signal 1.0} {:name \"a\" :top (external \"b\" TOP) :signal 1.0}])".into(),
            "E223",
            "main/v/bank/a",
        ),
        ("(w/project \"g\" [{:id \"a\" :x 0 :y 0 :zoom 1} {:id \"a\" :x 1 :y 0 :zoom 1}])".into(), "E223", "main/v/cam/a"),
        (format!("(w/transition {} {} 0.5)", img(&["a", "b"]), img(&["a"])), "E313", "same names"),
        (format!("(w/transition {} {} 0.5)", img(&["a"]), img(&["a", "b"])), "E313", "same names"),
        (format!("(w/transition {} {} 0.5)", img(&["a", "b"]), img(&["a", "c"])), "E313", "right image named b"),
        (format!("(w/transition {} {} 0.5)", img(&["a", "b"]), img(&["a", "a"])), "E313", "right image named a"),
        (format!("(w/transition {} {} 0.5)", img(&["a", "a"]), img(&["a", "b"])), "E223", "main/v/fade/a"),
        (format!("(w/transition {} {} 0.5)", img(&["a", "a"]), img(&["a", "a"])), "E313", "right image named a"),
    ] {
        let d = *logical(&source("", &format!("(outputs :v {call})"))).err().unwrap_or_else(|| panic!("accepted {call}"));
        assert_eq!(d.code, want, "{call}: {}", d.message);
        assert!(d.message.contains(message), "{call}: {}", d.message);
        assert!(d.primary.is_some() && !d.secondary.is_empty(), "the caller is shown: {d:?}");
    }
    // Two instances of one workload need their own names.
    let one = format!("(w/controls [{}])", field("k"));
    assert_eq!(code(logical(&source("", &format!("(outputs :v (concat {one} {one}))")))), "E223");
    let p = ok(logical(&source("", &format!("(let [l {one} r {one}] (outputs :v (concat l r)))")))).program;
    assert_eq!(p.bindings.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["main/l/ui/k", "main/r/ui/k"]);
}

#[test]
fn example_uses_every_workload() {
    let src = read("examples/offline/workloads.tdl");
    let l = ok(job(&src, true, |j| j.logical()));
    assert!(l.warnings.is_empty() && l.certificate.unresolved.is_empty());
    assert_eq!(l.files.len(), 3, "the example, the library and its macro module");
    let g = ok(native(&src)).graph;
    ok(g.require_applicable());
    for id in [
        "controls/ui/gain",
        "profile/prof/level",
        "trails/trail/titles",
        "bank/mix",
        "transition/fade/camera",
        "mapping/osc/mute",
        "project/win/side",
    ] {
        assert!(g.node(&format!("main/{id}")).is_some(), "{id}");
    }
    assert!(g.node("main/controls/ui/title").is_none() && g.node("main/profile/prof/monitor").is_none());
    let trail = g.node("main/trails/feedback/camera").unwrap();
    // Measured: a Feedback TOP without a wire has an error, so the image itself starts the loop.
    assert_eq!(trail.inputs.len(), 1);
    assert_eq!(trail.params["top"], Driver::Reference { target: "main/trails/trail/camera".into() });
}
