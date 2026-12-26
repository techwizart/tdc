//! Time, state, cycles and effect order (A6). Traces come from the CPU model with one frame per tick;
//! they say nothing about the cook order of TouchDesigner.
use crate::common::*;
use proptest::prelude::*;
use std::collections::BTreeMap;
use tdl::diag::{Diagnostic, Res};
use tdl::expand::Budget;
use tdl::ir::Program;
use tdl::lower::Level;
use tdl::sim::{Sim, Val};

const DT: f64 = 1.0 / 60.0;

fn value(s: &mut Sim, kv: &[(&str, f32)], out: &str) -> f32 {
    let f = ok(s.step(&inputs(kv), None, DT));
    f.output(out).and_then(Val::f32).unwrap_or_else(|| panic!("{out}: {f:?}"))
}

fn sim(p: &Program) -> Sim<'_> {
    ok(Sim::new(p, target()))
}

fn error(r: Res<Program>) -> Box<Diagnostic> {
    match r {
        Ok(p) => panic!("accepted\n{}", p.listing()),
        Err(d) => d,
    }
}

fn strict(text: &str) -> Res<tdl::compiler::Logical> {
    let none = BTreeMap::new();
    tdl::compiler::Job { file: "t.tdl", text, sources: &none, patch: "main", target: target(), budget: Budget::default(), strict: true }
        .logical()
}

// ---------------------------------------------------------------- instantaneous cycles

#[test]
fn f13_a_delayed_edge_does_not_excuse_another_cycle() {
    // main/h is delayed and belongs to the same component as main/a and main/b.
    let src = |inner: &str| {
        format!(
            "(module t)\n(defpatch main [[ext TOP]]\n (state h TOP :init (black-like ext) :clock :frame :key \"h\")\n (let [o (rec [[a TOP] (cross {inner} (prev h) :amount 0.5) [b TOP] (cross a ext :amount 0.25)] b)]\n  (next h o)\n  (outputs :v o)))"
        )
    };
    let text = src("b");
    let d = error(compile(&text));
    assert_eq!(d.code, "E410");
    assert!(d.message.contains(" -> ") && !d.message.contains("prev"), "only the instantaneous cycle is shown: {}", d.message);
    let spans: Vec<&str> = d.primary.iter().chain(d.secondary.iter().map(|l| &l.span)).map(|s| &text[s.start..s.end]).collect();
    assert_eq!(spans.len(), 2, "{d:?}");
    assert!(spans.contains(&"(cross b (prev h) :amount 0.5)") && spans.contains(&"(cross a ext :amount 0.25)"), "{spans:?}");
    // Without the instantaneous edge the same component is accepted.
    let p = ok(compile(&src("ext")));
    assert_eq!(p.states.len(), 1);
}

#[test]
fn every_kind_of_reference_counts_as_an_edge() {
    let two = |a: &str, b: &str| patch("[ext TOP]", &format!("(outputs :v (rec [[a TOP] {a} [b TOP] {b}] b))"));
    let wire = "(td/nullTOP :id \"n\" :inputs [a])";
    for a in [
        "(td/levelTOP :id \"l\" :inputs [b])",
        "(td/levelTOP :id \"l\" :inputs [ext] :brightness1 (td-expr F32 :reads {:s (ref b)} :body (* 0.5 (property :s :width))))",
        "(td/levelTOP :id \"l\" :inputs [ext] :brightness1 (py-expr F32 :source (asset \"e.py\") :reads [(param (ref b) :opacity)] :reason \"r\"))",
        "(td/levelTOP :id \"l\" :inputs [ext] :after [b])",
        "(td/feedbackTOP :id \"l\" :inputs [b])",
        "(td/feedbackTOP :id \"l\" :inputs [ext] :top (ref b) :after [b])",
        "(cross ext (black-like b) :amount 0.5)",
    ] {
        assert_eq!(error(two(a, wire)).code, "E410", "{a}");
    }
    // A bind follows one parameter. Nothing drives that one, so there is no circle, but whether the host agrees is not confirmed.
    let bound = "(td/levelTOP :id \"l\" :inputs [ext] :brightness1 (bind (param (ref b) :opacity)))";
    let through = |opacity: &str| format!("(td/levelTOP :id \"n\" :inputs [a] {opacity})");
    ok(two(bound, &through("")));
    assert_eq!(error(two(bound, &through(":opacity (bind (param (ref a) :brightness1))"))).code, "E410");
    assert_eq!(error(two(bound, &through(":opacity (td-expr F32 :reads {:a (ref a)} :body (property :a :width))"))).code, "E410");
    // The reference that a feedback operator reads is one frame old.
    ok(two("(td/feedbackTOP :id \"l\" :inputs [ext] :top (ref b))", wire));
    // A channel that drives a parameter is an edge between families.
    let r = patch(
        "[c CHOP]",
        "(outputs :v (rec [[a CHOP] (td/mathCHOP :id \"m\" :inputs [c] :gain (channel b 0)) [b CHOP] (td/nullCHOP :id \"n\" :inputs [a])] b))",
    );
    assert_eq!(error(r).code, "E410");
}

#[test]
fn writers_that_read_parameters_of_each_other_have_no_order() {
    let r = patch(
        "[a CHOP]",
        "(outputs :v (rec [[x CHOP] (td/oscoutCHOP :id \"x\" :inputs [a] :port (td-expr Int :reads {:y (ref y)} :body (param :y :localport))) [y CHOP] (td/oscoutCHOP :id \"y\" :inputs [a] :port (td-expr Int :reads {:x (ref x)} :body (param :x :localport)))] y))",
    );
    assert_eq!(error(r).code, "E452");
}

/// What parameter `k` of one operator reads of another: the value of a parameter, a channel, or nothing.
#[derive(Clone, Copy, Debug)]
enum Reads {
    Nothing,
    Value(usize, usize),
    Channel(usize),
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// The program, the finished network and a plain search over operators and parameters agree about what is a circle.
    #[test]
    fn values_and_operators_are_told_apart_everywhere(
        rows in prop::collection::vec(prop::collection::vec(prop_oneof![
            2 => Just(Reads::Nothing),
            3 => (0usize..4, 0usize..3).prop_map(|(o, p)| Reads::Value(o, p)),
            1 => (0usize..4).prop_map(Reads::Channel),
        ], 3), 2..5)
    ) {
        const P: [&str; 3] = ["const0value", "const1value", "const2value"];
        let n = rows.len();
        let form = |o: usize| {
            let one = |k: usize| match rows[o][k] {
                Reads::Value(x, p) if x < n => format!(" :{} (td-expr F32 :reads {{:s (ref o{x})}} :body (param :s :{}))", P[k], P[p]),
                Reads::Channel(x) if x < n => format!(" :{} (td-expr F32 :reads {{:s (ref o{x})}} :body (channel :s 0))", P[k]),
                _ => String::new(),
            };
            format!("[o{o} CHOP] (td/constantCHOP :id \"o{o}\"{}{}{})", one(0), one(1), one(2))
        };
        let all: Vec<String> = (0..n).map(form).collect();
        let text = format!("(module t)\n(defpatch main []\n (outputs :v (rec [{}] o0)))", all.join(" "));
        // Operators first, then their parameters.
        let size = 4 * n;
        let mut reach = vec![vec![false; size]; size];
        for (o, row) in rows.iter().enumerate() {
            for (k, r) in row.iter().enumerate() {
                let me = n + 3 * o + k;
                match *r {
                    Reads::Value(x, p) if x < n => reach[n + 3 * x + p][me] = true,
                    Reads::Channel(x) if x < n => reach[x][me] = true,
                    _ => continue,
                }
                reach[me][o] = true;
            }
        }
        for k in 0..size {
            for i in 0..size {
                for j in 0..size {
                    reach[i][j] |= reach[i][k] && reach[k][j];
                }
            }
        }
        let cyclic = (0..size).any(|i| reach[i][i]);
        match native_with(&text, Level::References, &[], BTreeMap::new()) {
            Err(d) => prop_assert!(cyclic && d.code == "E410", "{d}\n{text}"),
            Ok(m) => {
                prop_assert!(!cyclic, "{text}");
                prop_assert!(m.graph.check(target()).is_ok());
                // The same operators with one more read that closes a circle: the network says so without the program.
                let mut g = m.graph;
                let last = tdl::graph::Driver::Expression { expr: "op('o0')[0]".into(), reads: vec!["main/o0".into()], values: Default::default(), source: "td-expr".into() };
                g.nodes.iter_mut().find(|x| x.name == "o0").unwrap().params.insert("const3value".into(), last);
                prop_assert_eq!(code(g.check(target())), "E410");
            }
        }
    }
}

#[test]
fn names_that_only_refer_to_each_other_are_a_cycle() {
    for bs in [
        "[a TOP] a",
        "[a TOP] b [b TOP] a",
        "[a TOP] b [b TOP] c [c TOP] a",
        "[c TOP] (td/nullTOP :id \"n\" :inputs [a]) [a TOP] b [b TOP] a",
    ] {
        assert_eq!(error(patch("[ext TOP]", &format!("(outputs :v (rec [{bs}] a))"))).code, "E410", "{bs}");
    }
    let p = ok(patch("[ext TOP]", "(outputs :v (rec [[a TOP] b [b TOP] c [c TOP] (td/nullTOP :id \"n\" :inputs [ext])] a))"));
    assert_eq!(p.bindings.len(), 2);
    assert_eq!(error(patch("[x (Signal F32)]", "(outputs :v (rec [[a (Signal F32)] (+ x 1.0)] a))")).code, "E210");
}

#[derive(Clone, Copy, Debug)]
enum Src {
    Ext,
    Now(usize),
    Before(usize),
}

fn source(n: usize) -> impl Strategy<Value = Src> {
    prop_oneof![Just(Src::Ext), (0..n).prop_map(Src::Now), (0..n).prop_map(Src::Before)]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(1500), ..ProptestConfig::default() })]

    /// Acceptance equals the absence of a cycle in the transitive closure, and accepted graphs follow the recurrence.
    #[test]
    fn recursive_graphs_match_a_reachability_oracle(g in (1usize..5).prop_flat_map(|n| proptest::collection::vec((source(n), source(n)), n)), xs in proptest::collection::vec(-4i8..4, 5)) {
        let n = g.len();
        let operand = |s: Src, i: usize, k: usize| match s {
            Src::Ext => "ext".to_string(),
            Src::Now(j) => format!("n{j}"),
            Src::Before(j) => format!("(td/feedbackTOP :id \"f{i}x{k}\" :top (ref n{j}))"),
        };
        let bs: Vec<String> = g.iter().enumerate().map(|(i, (a, b))| format!("[n{i} TOP] (cross {} {} :amount 0.25)", operand(*a, i, 0), operand(*b, i, 1))).collect();
        let text = format!("(module t) (defpatch main [[ext TOP]] (outputs :v (rec [{}] n0)))", bs.join(" "));
        let mut reach = vec![vec![false; n]; n];
        for (i, (a, b)) in g.iter().enumerate() {
            for s in [a, b] {
                if let Src::Now(j) = s {
                    reach[*j][i] = true;
                }
            }
        }
        for k in 0..n {
            for i in 0..n {
                for j in 0..n {
                    reach[i][j] |= reach[i][k] && reach[k][j];
                }
            }
        }
        let cyclic = (0..n).any(|i| reach[i][i]);
        let p = match compile(&text) {
            Err(d) => {
                prop_assert!(cyclic && d.code == "E410", "{d}\n{text}");
                return Ok(());
            }
            Ok(p) => p,
        };
        prop_assert!(!cyclic, "accepted\n{text}");
        ok(native_with(&text, Level::Native, &[], BTreeMap::new()));
        let (mut s, mut t) = (sim(&p), sim(&p));
        ok(t.permute(|i| (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        let mut old = vec![0f32; n];
        for x in xs {
            let ext = x as f32 / 2.0;
            // Independent evaluation: repeat until every node has a value.
            let mut now: Vec<Option<f32>> = vec![None; n];
            for _ in 0..n {
                for i in 0..n {
                    let get = |s: Src| match s {
                        Src::Ext => Some(ext),
                        Src::Now(j) => now[j],
                        Src::Before(j) => Some(old[j]),
                    };
                    if let (Some(a), Some(b)) = (get(g[i].0), get(g[i].1)) {
                        now[i] = Some(a * 0.75 + b * 0.25);
                    }
                }
            }
            old = now.into_iter().map(|v| v.expect("acyclic")).collect();
            prop_assert_eq!(value(&mut s, &[("ext", ext)], "v"), old[0], "{}", text);
            prop_assert_eq!(value(&mut t, &[("ext", ext)], "v"), old[0]);
        }
    }

    /// Every cell reads the previous tick, whatever the evaluation order.
    #[test]
    fn updates_commit_together(m in (1usize..5).prop_flat_map(|n| proptest::collection::vec(proptest::collection::vec(-3i8..4, n), n)), init in proptest::collection::vec(-4i8..4, 4), seed in any::<u64>()) {
        let n = m.len();
        let q = |x: i8| x as f32 / 4.0;
        let states: String = (0..n).map(|i| format!("(state s{i} (Signal F32) :init {:?} :clock :frame :key \"s{i}\") ", q(init[i]))).collect();
        let next = |i: usize| format!("(+ 0.0 {})", (0..n).map(|j| format!("(* {:?} (prev s{j}))", q(m[i][j]))).collect::<Vec<_>>().join(" "));
        let lets: String = (0..n).map(|i| format!("n{i} {} ", next(i))).collect();
        let nexts: String = (0..n).map(|i| format!("(next s{i} n{i}) ")).collect();
        let outs: String = (0..n).map(|i| format!(":o{i} n{i} ")).collect();
        let p = ok(compile(&format!("(module t) (defpatch main [] {states} (let [{lets}] {nexts} (outputs {outs})))")));
        let mut a = sim(&p);
        let mut b = sim(&p);
        ok(b.permute(|i| (i as u64).wrapping_add(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        let mut x: Vec<f32> = (0..n).map(|i| q(init[i])).collect();
        for _ in 0..5 {
            x = (0..n).map(|i| (0..n).fold(0.0f32, |acc, j| acc + q(m[i][j]) * x[j])).collect();
            let f = ok(a.step(&BTreeMap::new(), None, DT));
            let g = ok(b.step(&BTreeMap::new(), None, DT));
            prop_assert_eq!(&f.values, &g.values);
            prop_assert_eq!(f.outputs.iter().map(|o| o.1.f32().unwrap()).collect::<Vec<_>>(), x.clone());
            prop_assert_eq!(a.export(), b.export());
        }
    }
}

// ---------------------------------------------------------------- state cells

const SWAP: &str = "(state a (Signal F32) :init 1.0 :clock :frame :key \"a\") (state b (Signal F32) :init 0.0 :clock :frame :key \"b\")";

#[test]
fn f14_both_cells_read_the_previous_tick() {
    let p = ok(patch("", &format!("{SWAP} (let [x (* 0.5 (prev b)) y (* 0.5 (prev a))] (next a x) (next b y) (outputs :a x :b y))")));
    for order in [0u64, u64::MAX] {
        let mut s = sim(&p);
        ok(s.permute(|i| i as u64 ^ order));
        let f = ok(s.step(&BTreeMap::new(), None, DT));
        assert_eq!([f.output("a").unwrap().f32(), f.output("b").unwrap().f32()], [Some(0.0), Some(0.5)]);
        let cells: Vec<Option<f32>> = s.export().values().map(|c| c.value.f32()).collect();
        assert_eq!(cells, [Some(0.0), Some(0.5)]);
    }
}

#[test]
fn delayed_self_loops_are_accepted() {
    let hold = ok(patch("", "(state s (Signal F32) :init 3.0 :clock :frame :key \"s\") (next s (prev s)) (outputs :v (prev s))"));
    let mut s = sim(&hold);
    assert_eq!([value(&mut s, &[], "v"), value(&mut s, &[], "v")], [3.0, 3.0]);
    let count =
        ok(patch("", "(state n (Signal F32) :init 0.0 :clock :frame :key \"n\") (let [m (+ (prev n) 1.0)] (next n m) (outputs :v m))"));
    let mut s = sim(&count);
    assert_eq!([value(&mut s, &[], "v"), value(&mut s, &[], "v"), value(&mut s, &[], "v")], [1.0, 2.0, 3.0]);
    // The same loop through a native operator, compared with its recurrence.
    let p = ok(patch(
        "[x TOP]",
        "(outputs :v (rec [[r TOP] (td/crossTOP :id \"mix\" :inputs [x (td/feedbackTOP :id \"fb\" :top (ref r))] :cross 0.75)] r))",
    ));
    let mut s = sim(&p);
    let mut y = 0.0f32;
    for x in [1.0f32, 0.0, 0.0, 1.0] {
        y = x * 0.25 + y * 0.75;
        assert_eq!(value(&mut s, &[("x", x)], "v"), y);
    }
}

#[test]
fn a_cell_has_one_initializer_and_one_update() {
    let f32s = "(state s (Signal F32) :init 0.0 :clock :frame :key \"s\")";
    for (what, body) in [
        ("two writes", format!("{f32s} (next s 1.0) (next s 2.0) (outputs :v (prev s))")),
        ("a write in an inner let as well", format!("{f32s} (next s 1.0) (let [x (let [y 1.0] (next s y) y)] (outputs :v x))")),
        ("no write", format!("{f32s} (outputs :v (prev s))")),
        ("no initializer", "(state s (Signal F32) :clock :frame :key \"s\") (next s 1.0) (outputs :v (prev s))".into()),
        (
            "own previous value as initializer",
            "(state s (Signal F32) :init (prev s) :clock :frame :key \"s\") (next s 1.0) (outputs :v (prev s))".into(),
        ),
        ("read without prev", format!("{f32s} (next s 1.0) (outputs :v s)")),
        ("write to a value", format!("{f32s} (next s 1.0) (let [x 1.0] (next x 2.0) (outputs :v (prev s)))")),
        ("prev of a value", format!("{f32s} (next s 1.0) (let [x 1.0] (outputs :v (prev x)))")),
        ("not a signal", "(state s Str :init \"a\" :clock :frame :key \"s\") (next s \"b\") (outputs :v 1.0)".into()),
    ] {
        assert_eq!(error(patch("[x (Signal F32)]", &body)).code, "E420", "{what}");
    }
    // The initializer comes before every value of the body, so it cannot name one.
    let later = "(state s (Signal F32) :init y :clock :frame :key \"s\") (let [y (+ (prev s) 1.0)] (next s y) (outputs :v y))";
    assert_eq!(error(patch("", later)).code, "E201");
    assert_eq!(error(patch("", &f32s.replace(":frame", ":audio"))).code, "E210");
    assert_eq!(
        error(patch("", &format!("{f32s} (state s (Signal F32) :init 0.0 :clock :frame :key \"t\") (next s 1.0) (outputs :v (prev s))")))
            .code,
        "E202"
    );
    assert_eq!(error(patch("", &format!("{f32s} (state t (Signal F32) :init 0.0 :clock :frame :key \"s\") (next s 1.0) (next t 1.0) (outputs :v (prev s) :w (prev t))"))).code, "E223");
}

#[test]
fn an_initializer_may_read_an_input_or_an_earlier_cell() {
    let p = ok(patch(
        "[x (Signal F32)]",
        "(state a (Signal F32) :init (* x 2.0) :clock :frame :key \"a\") (state b (Signal F32) :init (+ (prev a) 1.0) :clock :frame :key \"b\") (next a (prev b)) (next b (prev a)) (outputs :a (prev a) :b (prev b))",
    ));
    let mut s = sim(&p);
    let mut step = |x: f32| {
        let f = ok(s.step(&inputs(&[("x", x)]), None, DT));
        (f.output("a").unwrap().f32().unwrap(), f.output("b").unwrap().f32().unwrap())
    };
    // The initializer is used on the first tick only.
    assert_eq!([step(1.0), step(50.0), step(50.0)], [(2.0, 3.0), (3.0, 2.0), (2.0, 3.0)]);
}

#[test]
fn the_active_branch_decides_what_is_written() {
    let src = |c: &str, other: &str| {
        format!(
            "(state s (Signal F32) :init 0.0 :clock :frame :key \"s\") (outputs :v (if {c} (let [y (+ (prev s) 1.0)] (next s y) y) {other}))"
        )
    };
    let p = ok(patch("", &src("true", "0.0")));
    let mut s = sim(&p);
    assert_eq!([value(&mut s, &[], "v"), value(&mut s, &[], "v")], [1.0, 2.0]);
    // On the other path the cell has no update. Holding must be written out.
    let d = error(patch("", &src("false", "(prev s)")));
    assert!(d.code == "E420" && d.message.contains("(next s (prev s))"), "{d}");
    ok(patch("", &src("false", "(let [z 1.0] (next s (prev s)) z)")));
    // A condition per tick selects a value; the update itself is unconditional.
    let p = ok(patch(
        "[go (Signal F32)]",
        "(state s (Signal F32) :init 0.0 :clock :frame :key \"s\") (let [y (select (> go 0.0) (+ (prev s) 1.0) (prev s))] (next s y) (outputs :v y))",
    ));
    let mut s = sim(&p);
    assert_eq!([1.0, 0.0, 1.0].map(|g| value(&mut s, &[("go", g)], "v")), [1.0, 1.0, 2.0]);
}

const TWO: &str = "(state a (Signal F32) :init 0.0 :clock :frame :key \"a\") (state b (Signal F32) :init 0.0 :clock :frame :key \"b\")
  (let [x (+ (prev a) 1.0) y (+ (prev b) 1.0) l (lag u :key \"l\" :attack (seconds 0.1) :release (seconds 0.1))] (next a x) (next b y) (outputs :a x :b y :l l))";

#[test]
fn undemanded_state_is_held_and_reset_restarts_it() {
    let p = ok(patch("[u (Signal F32)]", TWO));
    let mut s = sim(&p);
    let u = inputs(&[("u", 1.0)]);
    ok(s.step(&u, None, DT));
    for _ in 0..3 {
        ok(s.step(&u, Some(&["a"]), DT));
    }
    let f = ok(s.step(&u, None, DT));
    assert_eq!((f.output("a").unwrap().f32(), f.output("b").unwrap().f32(), f.tick), (Some(5.0), Some(2.0), 5));
    let mut twice = sim(&p);
    let first = ok(twice.step(&u, None, DT)).output("l").cloned();
    assert_eq!(ok(twice.step(&u, None, DT)).output("l"), f.output("l"), "the follower advanced only when it was demanded");
    s.reset();
    assert!(s.export().is_empty());
    let f = ok(s.step(&u, None, DT));
    assert_eq!((f.output("a").unwrap().f32(), f.output("l").cloned(), f.tick), (Some(1.0), first, 1));
    // An empty demand evaluates and commits nothing.
    let before = s.export();
    assert!(ok(s.step(&u, Some(&[]), DT)).values.is_empty());
    assert_eq!(s.export(), before);
}

#[test]
fn state_moves_to_a_compatible_program_only() {
    let p = ok(patch("[u (Signal F32)]", TWO));
    let mut s = sim(&p);
    (0..3).for_each(|_| drop(ok(s.step(&inputs(&[("u", 1.0)]), None, DT))));
    let saved = s.export();
    assert_eq!(saved.keys().collect::<Vec<_>>(), ["main/a", "main/b", "main/l"]);
    // Another coefficient, another order and a new cell keep the old values.
    let edited = TWO
        .replace("(prev a) 1.0", "(prev a) 10.0")
        .replace("(outputs", "(next c 7.0) (outputs :c (prev c)")
        .replace("\n", " (state c (Signal F32) :init 4.0 :clock :frame :key \"c\")\n");
    let q = ok(patch("[u (Signal F32)]", &edited));
    let mut t = sim(&q);
    ok(t.import(&saved));
    let f = ok(t.step(&inputs(&[("u", 1.0)]), None, DT));
    let expected = ok(s.step(&inputs(&[("u", 1.0)]), None, DT));
    let of = |f: &tdl::sim::Frame, k: &str| f.output(k).unwrap().f32().unwrap();
    assert_eq!((of(&f, "a"), of(&f, "b"), of(&f, "c")), (13.0, 4.0, 4.0));
    assert_eq!(f.output("l"), expected.output("l"));
    // The same identity with another kind or type is refused as a whole.
    for (what, body) in [
        ("type", TWO.replace("state b (Signal F32) :init 0.0", "state b (Signal Int) :init 0").replace("(prev b) 1.0", "(prev b) 1")),
        (
            "kind",
            TWO.replace("\n", " (state k (Signal F32) :init 0.0 :clock :frame :key \"l\")\n")
                .replace("(lag u :key \"l\" :attack (seconds 0.1) :release (seconds 0.1))", "u")
                .replace("(next a x)", "(next k (prev k)) (next a x)"),
        ),
    ] {
        let q = ok(patch("[u (Signal F32)]", &body));
        assert!(q.states.len() >= 3);
        let mut t = sim(&q);
        ok(t.step(&inputs(&[("u", 1.0)]), None, DT));
        let own = t.export();
        assert_eq!(code(t.import(&saved)), "E730", "{what}");
        assert_eq!(t.export(), own, "{what}: a refused import changes nothing");
    }
}

#[test]
fn modeled_operator_memory_is_saved_too() {
    let src = "(outputs :l (td/lagCHOP :id \"l\" :inputs [c] :lag1 0.1 :lag2 0.1) :r (rec [[r TOP] (td/crossTOP :id \"mix\" :inputs [x (td/feedbackTOP :id \"fb\" :top (ref r))] :cross 0.5)] r))";
    let p = ok(patch("[c CHOP] [x TOP]", src));
    let i = inputs(&[("c", 1.0), ("x", 1.0)]);
    let (mut a, mut b) = (sim(&p), sim(&p));
    ok(a.step(&i, None, DT));
    ok(b.import(&a.export()));
    assert_eq!(a.export().len(), 2);
    assert_eq!(ok(a.step(&i, None, DT)).outputs, ok(b.step(&i, None, DT)).outputs);
}

// ---------------------------------------------------------------- unknown references

#[test]
fn strict_mode_needs_a_contract_for_dynamic_references() {
    let level = |v: &str| format!("(module t) (defpatch main [[x TOP]] (outputs :v (td/levelTOP :id \"l\" :inputs [x] :brightness1 {v})))");
    let py = |reads: &str| level(&format!("(py-expr F32 :source (asset \"e.py\") {reads} :reason \"r\")"));
    let d = strict(&py("")).err().unwrap();
    assert!(d.code == "W312" && d.message.contains(":reads"), "{d}");
    ok(strict(&py(":reads [(ref x)]")));
    // Outside strict mode the gap is recorded.
    let none = BTreeMap::new();
    let text = py("");
    let job = tdl::compiler::Job {
        file: "t.tdl",
        text: &text,
        sources: &none,
        patch: "main",
        target: target(),
        budget: Budget::default(),
        strict: false,
    };
    assert_eq!(ok(job.logical()).certificate.unresolved.len(), 1);
    // An operator without an adapter may hide state, effects and references.
    assert_eq!(strict("(module t) (defpatch main [] (outputs :v (td/waveCHOP :id \"w\")))").err().unwrap().code, "W312");
    // Callback code that does not declare its state is unknown as well.
    let callback = |state: &str| {
        format!(
            "(module t) (extern f :kind :python-callback :operator :scriptCHOP :asset \"f.py\" :entry \"onCook\" :inputs [CHOP] :outputs [CHOP] {state} :reason \"r\") (defpatch main [[c CHOP]] (outputs :v (f c :id \"f\")))"
        )
    };
    assert_eq!(strict(&callback("")).err().unwrap().code, "W312");
    ok(strict(&callback(":state :none")));
}

// ---------------------------------------------------------------- effects

fn send(id: &str, extra: &str) -> String {
    format!("(td/oscoutCHOP :id \"{id}\" :inputs [a] {extra})")
}

#[test]
fn f39_external_writes_need_an_order() {
    let two = |x: &str, y: &str| patch("[a CHOP]", &format!("(let [x {x} y {y}] (outputs :x x :y y))"));
    let d = error(two(&send("x", ""), &send("y", "")));
    assert_eq!((d.code.as_str(), d.secondary.len()), ("E452", 1));
    assert!(d.fixes[0].message.contains(":after") && d.message.contains("main/x") && d.message.contains("main/y"));
    // `:after` orders them, directly or through another operator.
    let p = ok(two(&send("x", ""), &send("y", ":after [x]")));
    let ranks = ok(tdl::validate::validate(&p, target(), false)).ranks;
    let at = |id: &str| ranks[p.bindings.iter().position(|b| b.path == id).unwrap()];
    assert!(at("main/x") < at("main/y"));
    ok(patch(
        "[a CHOP]",
        &format!("(let [x {} n (td/nullCHOP :id \"n\" :inputs [x]) y {}] (outputs :y y))", send("x", ""), send("y", ":after [n]")),
    ));
    // A wire between the writers is an order too.
    ok(patch("[a CHOP]", &format!("(let [x {} y (td/oscoutCHOP :id \"y\" :inputs [x])] (outputs :y y))", send("x", ""))));
    // Distinct named targets do not conflict. An unnamed target may be any of them.
    ok(two(&send("x", ":resource \"left\""), &send("y", ":resource \"right\"")));
    assert_eq!(error(two(&send("x", ":resource \"left\""), &send("y", ":resource \"left\""))).code, "E452");
    assert_eq!(error(two(&send("x", ":resource \"left\""), &send("y", ""))).code, "E452");
    // The same resource is shared across operator classes, different classes alone are not.
    let midi = |r: &str| format!("(td/midioutCHOP :id \"y\" :inputs [a] {r})");
    ok(two(&send("x", ""), &midi("")));
    assert_eq!(error(two(&send("x", ":resource \"desk\""), &midi(":resource \"desk\""))).code, "E452");
    // An order that contradicts the data flow is a cycle.
    let r = patch(
        "[a CHOP]",
        "(outputs :v (rec [[x CHOP] (td/oscoutCHOP :id \"x\" :inputs [a] :after [y]) [y CHOP] (td/oscoutCHOP :id \"y\" :inputs [x])] y))",
    );
    assert_eq!(error(r).code, "E410");
}

#[test]
fn effects_are_not_lost_in_loops_or_unused_names() {
    let r = patch("[a CHOP]", "(outputs :v (for [i (range 2) :key i] (td/oscoutCHOP :id \"o\" :inputs [a])))");
    assert_eq!(error(r).code, "E452");
    ok(patch("[a CHOP]", "(outputs :v (for [i (range 2) :key i] (td/oscoutCHOP :id \"o\" :inputs [a] :resource (str \"port\" i))))"));
    // A writer that no output uses still exists and still conflicts.
    let r = patch("[a CHOP]", &format!("(let [x {} y {}] (outputs :v a))", send("x", ""), send("y", "")));
    assert_eq!(error(r).code, "E452");
    // Writers in a branch that is not elaborated do not exist.
    ok(patch("[a CHOP]", &format!("(outputs :v (if true {} {}))", send("x", ""), send("y", ""))));
    let f = "(extern f :kind :python-callback :operator :scriptCHOP :asset \"f.py\" :entry \"onCook\" :inputs [CHOP] :outputs [CHOP] :state :none :effects [:external-write] :reason \"r\")";
    let r = compile(&format!("(module t) {f} (defpatch main [[a CHOP]] (let [x (f a :id \"x\") y (f a :id \"y\")] (outputs :x x :y y)))"));
    assert_eq!(error(r).code, "E452");
}

// ---------------------------------------------------------------- loops inside one tick

#[test]
fn iterate_runs_within_its_bound() {
    let run = |body: &str, x: f32| {
        let p = ok(patch("[x (Signal F32)]", &format!("(outputs :v {body})")));
        value(&mut sim(&p), &[("x", x)], "v")
    };
    assert_eq!(run("(iterate [y x] :max 5 (* y 2.0))", 1.5), 48.0);
    assert_eq!(run("(iterate [y x] :max 100 :while (< y 100.0) (* y 2.0))", 3.0), 192.0);
    assert_eq!(run("(iterate [y x] :max 100 :while (< y 100.0) (* y 2.0))", 200.0), 200.0);
    assert_eq!(run("(iterate [y x] :max 3 :while (< y 100.0) (* y 2.0))", 1.0), 8.0);
    // Carried values change together: a sequential update would give another number.
    assert_eq!(run("(get (iterate [a 0.0 b x] :max 10 [b (+ a b)]) :a)", 1.0), 55.0);
    // Newton's method against the library square root.
    let r = run("(iterate [y x] :max 20 (* 0.5 (+ y (/ x y))))", 7.0);
    assert!((r - 7f32.sqrt()).abs() < 1e-6);
    // The body sees values of the enclosing scope.
    assert_eq!(run("(let [k (+ x 1.0)] (iterate [y 0.0] :max 4 (+ y k)))", 1.0), 8.0);
}

#[test]
fn iterate_without_a_proven_bound_or_with_state_is_refused() {
    for body in [
        "(iterate [y x] (* y 2.0))",
        "(iterate [y x] :while (< y 9.0) (* y 2.0))",
        "(iterate [y x] :max 0 (* y 2.0))",
        "(iterate [y x] :max 5000 (* y 2.0))",
        "(iterate [y x] :max (+ 1 1) (* y 2.0))",
        "(iterate [y x] :max x (* y 2.0))",
        "(iterate [y x] :max 3 (iterate [z y] :max 3 (* z 2.0)))",
        "(iterate [y x] :max 3 (lag y :key \"k\" :attack (seconds 0.1) :release (seconds 0.1)))",
        "(iterate [y x] :max 3 (* y (channel (td/constantCHOP :id \"c\") 0)))",
        "(iterate [y x] :max 3 (* y (channel (external \"c\" CHOP) 0)))",
        "(iterate [y (td/constantCHOP :id \"c\")] :max 3 y)",
    ] {
        assert_eq!(error(patch("[x (Signal F32)]", &format!("(outputs :v {body})"))).code, "E451", "{body}");
    }
    let r = patch(
        "[x (Signal F32)]",
        "(state s (Signal F32) :init 0.0 :clock :frame :key \"s\") (next s x) (outputs :v (iterate [y x] :max 3 (+ y (prev s))))",
    );
    assert_eq!(error(r).code, "E451");
    assert_eq!(error(patch("[x (Signal F32)]", "(outputs :v (iterate [y x z x] :max 3 y))")).code, "E211");
    let d = error(patch("[x (Signal F32)]", "(outputs :v (iterate [y x] (* y 2.0)))"));
    assert!(d.fixes.len() >= 2, "alternatives are offered: {d:?}");
}

#[test]
fn iterate_has_no_native_backend() {
    let n = ok(native_with(
        "(module t) (defpatch main [[x (Signal F32)]] (outputs :v (iterate [y x] :max 5 (* y 2.0))))",
        Level::Declared,
        &[],
        BTreeMap::new(),
    ));
    assert!(n.graph.blockers.iter().any(|b| b.code == "E451"));
    assert_eq!(code(n.graph.require_applicable()), "E451");
    // An initial value that the host cannot be told is refused as well, not dropped.
    let src = |init: &str| {
        format!(
            "(module t) (defpatch main [[x TOP]] (state h TOP :init {init} :clock :frame :key \"h\") (let [i (cross x (prev h) :amount 0.5)] (next h i) (outputs :v i)))"
        )
    };
    let blockers = |init: &str| {
        ok(native_with(&src(init), Level::Native, &[], BTreeMap::new())).graph.blockers.iter().map(|b| b.code.clone()).collect::<Vec<_>>()
    };
    assert_eq!((blockers("(black-like x)"), blockers("x")), (vec![], vec!["E460".to_string()]));
}

#[test]
fn a_cycle_through_an_external_operator_is_not_excluded() {
    let text = "(module t) (defpatch main [] (outputs :v (td/levelTOP :id \"l\" :inputs [(external \"cam\" TOP)])))";
    let none = std::collections::BTreeMap::new();
    let job = tdl::compiler::Job {
        file: "t.tdl",
        text,
        sources: &none,
        patch: "main",
        target: target(),
        budget: Budget::default(),
        strict: false,
    };
    let open = ok(job.logical()).certificate.unresolved;
    assert!(open.iter().any(|u| u.contains("\"cam\"") && u.contains("cycle")), "{open:?}");
    let d = strict(text).err().unwrap();
    assert_eq!(d.code, "W312");
    assert!(d.message.contains("cycle"), "{}", d.message);
    // The author can state the contract. A wrong contract is an error, not a guess.
    ok(strict(&text.replace("TOP)]", "TOP :reads :none)]")));
    assert_eq!(strict(&text.replace("TOP)]", "TOP :reads :some)]")).err().unwrap().code, "E211");
}
