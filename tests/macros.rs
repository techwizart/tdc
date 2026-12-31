//! Modules and hygienic macros (prompt section A8), through the production frontend.
use crate::common::*;
use std::collections::BTreeMap;
use tdl::compiler::Job;
use tdl::diag::{Diagnostic, Res, Span};
use tdl::expand::{Budget, load};
use tdl::ir::Program;
use tdl::scalar::Lit;
use tdl::sim::{Sim, Val};

type Libs = BTreeMap<String, String>;

fn libs(v: &[(&str, &str)]) -> Libs {
    v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect()
}

fn build(text: &str, libs: &Libs, budget: Budget) -> Res<Program> {
    Job { file: "test.tdl", text, sources: libs, patch: "main", target: target(), budget, strict: false }.logical().map(|l| l.program)
}

/// Module `t` with top-level forms `defs` and one output `v`.
fn main(defs: &str, params: &str, body: &str) -> String {
    format!("(module t)\n{defs}\n(defpatch main [{params}] (outputs :v {body}))")
}

fn with(libs: &Libs, defs: &str, params: &str, body: &str) -> Res<Program> {
    build(&main(defs, params, body), libs, Budget::default())
}

fn plain(defs: &str, body: &str) -> Res<Program> {
    with(&Libs::new(), defs, "", body)
}

#[track_caller]
fn value(r: Res<Program>) -> serde_json::Value {
    ok(r).canonical()["outputs"][0][1].clone()
}

#[track_caller]
fn fails<T>(r: Res<T>, want: &str) -> Diagnostic {
    let d = *r.err().unwrap_or_else(|| panic!("accepted, expected {want}"));
    assert_eq!(d.code, want, "{}", d.message);
    d
}

fn slice<'a>(text: &'a str, s: &Span) -> &'a str {
    &text[s.start..s.end]
}

const LAG: &str = "(lag a :key \"k\" :attack (seconds 0.1) :release (seconds 0.1))";
const A: &str = "[a (Signal F32)]";
const DUP: &str = "(define-syntax dup (syntax-rules () ((_ x) (+ x x))))";
const TWICE: &str = "(define-syntax twice (syntax-rules () ((_ input) (let [shared input] (+ shared shared)))))";

#[test]
fn introduced_binders_do_not_capture_caller_names() {
    let cases = [
        // `let`, sequential and nested.
        ("((_ x y) (let [t x u y] (- u t)))", "(let [t 1.0 u 5.0] (m t u))", 4.0),
        ("((_ x y) (let [t x u y] (- u t)))", "(let [t 1.0 u 5.0] (m u (m t u)))", -1.0),
        // Lambda parameters.
        ("((_ xs e) (fold (fn [acc x] (+ acc e)) 0.0 xs))", "(let [acc 10.0 x 1.0] (m [1.0 2.0] (+ acc x)))", 22.0),
        // A loop variable.
        ("((_ n e) (at (for [i (range n) :key i] e) 0))", "(let [i 7.0] (m 3 i))", 7.0),
        // A binder supplied by the caller does bind the caller's expression.
        ("((_ v xs e) (fold (fn [acc v] (+ acc e)) 0.0 xs))", "(let [x 100.0] (m x [1.0 2.0] (* x x)))", 5.0),
    ];
    for (rule, body, want) in cases {
        assert_eq!(value(plain(&format!("(define-syntax m (syntax-rules () {rule}))"), body)), want, "{body}");
    }
    // A name bound by the template is invisible to the caller's code.
    let d = fails(plain("(define-syntax m (syntax-rules () ((_ e) (let [hidden 1.0] e))))", "(m hidden)"), "E201");
    assert!(d.message.contains("hidden"));
}

#[test]
fn introduced_operator_and_loop_binders_are_hygienic() {
    let m = "(define-syntax echo (syntax-rules () ((_ x k) (rec [[back TOP] (td/feedbackTOP :inputs [x] :top (ref out)) [out TOP] (cross x back :amount k)] out))))";
    let f = format!("{m} (defn trail [[back TOP] [out (Signal F32)]] TOP (echo back out))");
    let p = ok(with(&Libs::new(), &f, "[image TOP] [amount (Signal F32)]", "(trail image amount)"));
    let cross = p.canonical()["bindings"].as_array().unwrap().iter().find(|b| b["rhs"]["prim"] == "cross").unwrap()["rhs"]["args"].clone();
    assert_eq!(cross[0]["ref"], "main/image");
    assert_eq!(cross[1]["ref"], "main/v/back");
    assert_eq!(cross[2]["ref"], "main/amount");
    let m = "(define-syntax grow (syntax-rules () ((_ x n) (iterate [y x] :max n (+ y x)))))";
    let p = ok(with(&Libs::new(), m, "[y (Signal F32)]", "(grow y 3)"));
    let f = ok(ok(Sim::new(&p, target())).step(&[("y".to_string(), Lit::F32(2.0))].into(), None, 0.1));
    assert_eq!(f.output("v").and_then(Val::f32), Some(8.0));
}

#[test]
fn free_template_names_belong_to_the_defining_module() {
    let l = libs(&[
        ("deep", "(module deep) (def unit 100.0)"),
        (
            "lib",
            "(module lib) (use deep :as d) (def k 10.0) (deftype Num F32) (defn scale [[x F32]] F32 (* x k))
             (define-syntax by-k (syntax-rules () ((_ x) (* x k))))
             (define-syntax by-scale (syntax-rules () ((_ x) (scale x))))
             (define-syntax by-unit (syntax-rules () ((_ x) (+ x d/unit))))
             (define-syntax biggest (syntax-rules () ((_ x y) (max x y))))
             (define-syntax typed (syntax-rules () ((_ x) (at (map (fn [[v Num]] v) [x]) 0))))
             (define-syntax twice-k (syntax-rules () ((_ x) (by-k (by-k x)))))",
        ),
        ("other", "(module other) (def unit -1.0)"),
    ]);
    let defs = "(use lib :as m) (use other :as d) (def k 3.0) (deftype Num Str) (defn scale [[x F32]] F32 0.0) (defn max [[x F32] [y F32]] F32 0.0)";
    for (body, want) in [
        ("(m/by-k 2.0)", 20.0),
        ("(let [k 5.0] (m/by-k k))", 50.0),
        ("(m/by-k k)", 30.0),
        ("(m/by-scale 2.0)", 20.0),
        ("(let [scale 1.0] (m/by-scale scale))", 10.0),
        // The alias `d` of the template is the one of module `lib`.
        ("(m/by-unit d/unit)", 99.0),
        // A definition or a local of the caller does not replace a built-in used by the template.
        ("(m/biggest 1.0 2.0)", 2.0),
        ("(let [max 9.0] (m/biggest max 2.0))", 9.0),
        ("(m/typed 4.0)", 4.0),
        // The template uses another macro of its module.
        ("(m/twice-k 2.0)", 200.0),
    ] {
        assert_eq!(value(with(&l, defs, "", body)), want, "{body}");
    }
}

#[test]
fn literals_match_by_binding() {
    let m = "(define-syntax op (syntax-rules (to) ((_ a to b) (- b a)) ((_ a other b) 99.0)))";
    assert_eq!(value(plain(m, "(op 1.0 to 3.0)")), 2.0);
    for body in [
        "(let [to 0.0] (op 1.0 to 3.0))",
        "(at (for [to (range 1) :key to] (op 1.0 to 3.0)) 0)",
        "(at (map (fn [to] (op 1.0 to 3.0)) [1.0]) 0)",
    ] {
        assert_eq!(value(plain(m, body)), 99.0, "{body}");
    }
    assert_eq!(value(with(&Libs::new(), &format!("{m} (defn f [[to F32]] F32 (op 1.0 to 3.0))"), "", "(f 0.0)")), 99.0);
    // A keyword defined by the library matches only a name that denotes it.
    let l = libs(&[(
        "lib",
        "(module lib) (def to 0.0) (define-syntax op (syntax-rules (to) ((_ a to b) (- b a)) ((_ a other b) 99.0))) (define-syntax via (syntax-rules () ((_ a b) (op a to b))))",
    )]);
    assert_eq!(value(with(&l, "(use lib :as m)", "", "(m/op 1.0 to 3.0)")), 99.0);
    assert_eq!(value(with(&l, "(use lib :as m)", "", "(m/via 1.0 3.0)")), 2.0);
    let l = libs(&[("lib", "(module lib) (define-syntax op (syntax-rules (to) ((_ a to b) (- b a)) ((_ a other b) 99.0)))")]);
    assert_eq!(value(with(&l, "(use lib :as m)", "", "(m/op 1.0 to 3.0)")), 2.0);
    assert_eq!(value(with(&l, "(use lib :as m) (def to 0.0)", "", "(m/op 1.0 to 3.0)")), 99.0);
}

#[test]
fn local_names_shadow_macros() {
    let two = "(define-syntax two (syntax-rules () ((_ x) 2.0)))";
    assert_eq!(value(plain(two, "(two 1.0)")), 2.0);
    // The local is a number, so the call is an error rather than an expansion.
    for body in ["(let [two 5.0] (two 1.0))", "(at (map (fn [two] (two 1.0)) [5.0]) 0)", "(at (for [two (range 1) :key two] (two 1.0)) 0)"]
    {
        fails(plain(two, body), "E210");
    }
    fails(with(&Libs::new(), &format!("{two} (defn f [[two F32]] F32 (two 1.0))"), "", "(f 1.0)"), "E210");
    // The binding value is still outside the scope of the binder.
    assert_eq!(value(plain(two, "(let [two (two 1.0)] two)")), 2.0);
    // A local of the caller does not shadow a macro inside another template.
    assert_eq!(
        value(plain(&format!("{two} (define-syntax four (syntax-rules () ((_ x) (+ (two x) (two x)))))"), "(let [two 1.0] (four two))")),
        4.0
    );
    // A macro may be named after a built-in, and a definition cannot share the name of a macro.
    assert_eq!(value(plain("(define-syntax abs (syntax-rules () ((_ x) 7.0)))", "(abs 1.0)")), 7.0);
    fails(plain(&format!("{two} (def two 1.0)"), "two"), "E202");
}

#[test]
fn expansions_nest() {
    let cond = "(define-syntax pick (syntax-rules (else) ((_ (else v)) v) ((_ (c v) rest ...) (if c v (pick rest ...)))))";
    assert_eq!(value(plain(cond, "(pick (false 1.0) ((= 1 2) 2.0) ((= 1 1) 3.0) (else 4.0))")), 3.0);
    assert_eq!(value(plain(&format!("{cond} {TWICE}"), "(twice (pick (false 1.0) (else (twice (twice 1.0)))))")), 8.0);
    // Each recursion step introduces its own `t`.
    let sum = "(define-syntax total (syntax-rules () ((_ x) x) ((_ x y ...) (let [t x] (+ t (total y ...))))))";
    assert_eq!(value(plain(sum, "(let [t 1.0] (total t 10.0 t 100.0 t))")), 113.0);
    // `->` places its value before the step is expanded.
    assert_eq!(value(plain(&format!("{TWICE} {sum}"), "(-> 1.0 twice (total 5.0))")), 7.0);
}

#[test]
fn macros_define_functions_with_private_helpers() {
    let m = "(define-syntax defscale (syntax-rules () ((_ name factor) (begin (def ratio factor) (defn helper [[x F32]] F32 (* x ratio)) (defn name [[x F32]] F32 (helper x))))))";
    let defs = format!("{m} (defscale double 2.0) (defscale triple 3.0) (def ratio 50.0)");
    assert_eq!(value(plain(&defs, "(+ (double 1.0) (triple 10.0) ratio)")), 82.0);
    // The helper was introduced by the template, so only the template can name it.
    let d = fails(plain(&defs, "(helper 1.0)"), "E201");
    assert!(d.message.contains("helper"));
    fails(plain(&format!("{defs} (defscale double 4.0)"), "1.0"), "E202");
    // The same through another module, for functions and for macros that define macros.
    let l = libs(&[(
        "lib",
        &format!(
            "(module lib) (def base 7.0) {m}
        (define-syntax defconst (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) base))))))
        (define-syntax defall (syntax-rules () ((_ (name value) ...) (begin (def name value) ...))))"
        ),
    )]);
    let defs = "(use lib :as m) (def base 1.0) (m/defscale half 0.5) (m/defconst seven) (m/defall (p 1.0) (q 20.0))";
    assert_eq!(value(with(&l, defs, "", "(+ (half 1.0) (seven) p q)")), 28.5);
}

#[test]
fn repetitions_nest_and_agree() {
    let m = |rule: &str| format!("(define-syntax m (syntax-rules () {rule}))");
    let v = |x: &str| x.parse::<serde_json::Value>().unwrap();
    // Nested groups, each with its own length, and an outer variable used inside the inner group.
    let grouped = m("((_ (k v ...) ...) [[(* k v) ...] ...])");
    assert_eq!(
        value(plain(&grouped, "(m (2.0 1.0 2.0) (10.0 3.0))"))["collection"],
        v("[{\"collection\": [2.0, 4.0]}, {\"collection\": [30.0]}]")
    );
    let flat = m("((_ (v ...) ...) [v ... ...])");
    assert_eq!(value(plain(&flat, "(m (1.0 2.0) () (3.0))"))["collection"], v("[1.0, 2.0, 3.0]"));
    // Items after the repetition, vectors, and an empty repetition.
    let tail = m("((_ [x ... last] ...) [last ...])");
    assert_eq!(value(plain(&tail, "(m [1.0 2.0] [3.0])"))["collection"], v("[2.0, 3.0]"));
    let lets = m("((_ ((n e) ...) body) (let [(n e) ...] body))");
    assert_eq!(value(plain(&lets, "(m () 5.0)")), 5.0);
    assert_eq!(value(plain(&lets, "(m ((x 1.0) (y (+ x 1.0))) (+ x y))")), 3.0);
    // Two variables walk together; a record in the template is filled too.
    let pair = m("((_ (a ...) (b ...)) [(get {:x (- b a)} :x) ...])");
    assert_eq!(value(plain(&pair, "(m (1.0 2.0) (5.0 9.0))"))["collection"], v("[4.0, 7.0]"));
    let src = main(&pair, "", "(m (1.0 2.0) (5.0))");
    let d = fails(build(&src, &Libs::new(), Budget::default()), "E123");
    assert!(d.message.contains("`a` has 2, `b` has 1"), "{}", d.message);
    assert_eq!(slice(&src, d.primary.as_ref().unwrap()), "(m (1.0 2.0) (5.0))");
}

#[test]
fn malformed_and_unmatched_macros_are_reported() {
    let src = main("(define-syntax m (syntax-rules () ((_ a) a) ((_ a (b)) b)))", "", "(m 1.0 2.0)");
    let d = fails(build(&src, &Libs::new(), Budget::default()), "E123");
    assert_eq!(slice(&src, d.primary.as_ref().unwrap()), "(m 1.0 2.0)");
    assert_eq!((d.expected.as_deref(), d.actual.as_deref()), (Some("(_ a) | (_ a (b))"), Some("(m 1.0 2.0)")));
    for bad in [
        "(syntax-rules () ((_ a a) a))",
        "(syntax-rules () ((_ a ... b ...) 1.0))",
        "(syntax-rules () ((_ ... a) 1.0))",
        "(syntax-rules () ((_ a ...) a))",
        "(syntax-rules () ((_ a) (+ a ...)))",
        "(syntax-rules () ((_ a) [1.0 ...]))",
        "(syntax-rules () (_ 1.0))",
        "(syntax-rules () ((_ {:x a}) a))",
        "(syntax-rules (1) ((_ a) a))",
        "(fn [form] form)",
    ] {
        fails(plain(&format!("(define-syntax m {bad})"), "1.0"), "E123");
    }
    fails(plain("", "(let [x (define-syntax m (syntax-rules () ((_) 1.0)))] x)"), "E103");
}

#[test]
fn budgets_stop_expansion_and_evaluation() {
    let loops = "(define-syntax spin (syntax-rules () ((_ x) (spin x))))";
    let d = fails(plain(loops, "(spin 1.0)"), "E121");
    assert!(d.message.contains("128"), "{}", d.message);
    assert!(d.macro_stack.len() >= 100, "the stack shows the recursion: {}", d.macro_stack.len());
    let grows = "(define-syntax grow (syntax-rules () ((_ x ...) (grow x ... x ...))))";
    fails(plain(grows, "(grow 1.0)"), "E121");
    // The same growth hidden inside one argument.
    let deep = "(define-syntax deep (syntax-rules () ((_ x) (deep (x x)))))";
    let d = fails(plain(deep, "(deep 1.0)"), "E121");
    assert!(d.message.contains("100000 nodes"), "{}", d.message);
    // The limits are exact and configurable, so the smallest sufficient budget is reproducible.
    let steps = "(define-syntax count (syntax-rules () ((_) 0.0) ((_ x y ...) (+ x (count y ...)))))";
    let src = main(steps, "", "(count 1.0 2.0 3.0)");
    let run = |b: Budget| build(&src, &Libs::new(), b).map(|p| p.steps);
    let base = Budget::default();
    let least = |set: &dyn Fn(usize) -> Budget| (0..500).find(|n| run(set(*n)).is_ok()).expect("some budget is enough");
    let (b1, b2, b3) = (base.clone(), base.clone(), base.clone());
    let depth = |n| Budget { depth: n, ..b1.clone() };
    let nodes = |n| Budget { nodes: n, ..b2.clone() };
    let evals = |n| Budget { steps: n, ..b3.clone() };
    assert_eq!(least(&depth), 4);
    assert_eq!(least(&evals), ok(run(base.clone())));
    for (n, set) in [(4, &depth as &dyn Fn(usize) -> Budget), (least(&nodes), &nodes), (least(&evals), &evals)] {
        assert!(run(set(n)).is_ok());
        let d = fails(run(set(n - 1)), "E121");
        assert!(d.primary.is_some() && d.message.contains(&(n - 1).to_string()), "{}", d.message);
    }
    // Static evaluation is bounded without materializing the collection.
    let d = fails(plain("", "(count (range 9000000000000))"), "E121");
    assert!(d.message.contains("1000000"), "{}", d.message);
}

#[test]
fn stateful_and_effectful_arguments_are_not_duplicated() {
    let osc = "(td/oscoutCHOP :inputs [c] :netaddress \"h\" :port 1)";
    let pair = "(define-syntax pair (syntax-rules () ((_ x) [x x])))";
    let each = "(define-syntax each (syntax-rules () ((_ x n ...) [(+ x n) ...])))";
    let nested = format!("{DUP} (define-syntax outer (syntax-rules () ((_ x) (dup x))))");
    let through = format!("{DUP} (defn follow [[a (Signal F32)]] (Signal F32) {LAG})");
    for (defs, params, body) in [
        (DUP, A, format!("(dup {LAG})")),
        // Inside a larger expression, through a function, through another macro.
        (DUP, A, format!("(dup (* 2.0 (+ 1.0 {LAG})))")),
        (&*through, A, "(dup (follow a))".to_string()),
        (&*nested, A, format!("(outer {LAG})")),
        (pair, "[c CHOP]", format!("(pair {osc})")),
        // One argument repeated by an ellipsis over another one.
        (each, A, format!("(each {LAG} 1.0 2.0)")),
        // The same with distinct names, which would otherwise create two states without a word.
        (
            "(define-syntax all (syntax-rules () ((_ x (n ...) e) (let [(n x) ...] e))))",
            A,
            "(all (lag a :attack (seconds 0.1) :release (seconds 0.1)) (p q) (+ p q))".to_string(),
        ),
        // Separate instance names do not make the duplication intentional.
        (
            "(define-syntax two (syntax-rules () ((_ x) (let [p x q x] (+ p q)))))",
            "[c CHOP] [a (Signal F32)]",
            "(two (lag a :attack (seconds 0.1) :release (seconds 0.1)))".to_string(),
        ),
    ] {
        let d = fails(with(&Libs::new(), defs, params, &body), "E122");
        assert!(d.message.contains("more than once") && d.message.contains("clone"), "{}", d.message);
    }
    // A pure argument may be repeated, and one use per argument is not a duplicate.
    assert_eq!(value(plain(DUP, "(dup (+ 1.0 2.0))")), 6.0);
    ok(with(&Libs::new(), each, A, &format!("(each {LAG} 1.0)")));
    ok(with(&Libs::new(), DUP, A, &format!("(let [s {LAG}] (dup s))")));
    // Only the selected branch creates state.
    let choose = "(define-syntax choose (syntax-rules () ((_ c x) (if c (+ x 1.0) x))))";
    assert_eq!(ok(with(&Libs::new(), choose, A, &format!("(choose true {LAG})"))).states.len(), 1);
}

#[test]
fn f19_let_shares_one_state_and_clone_makes_two() {
    // The caller already uses the name that the template binds.
    let p = ok(with(&Libs::new(), TWICE, "[shared (Signal F32)] [a (Signal F32)]", &format!("(twice (+ shared {LAG}))")));
    assert_eq!((lags(&p), p.states.len()), (1, 1));
    let add = p.bindings.iter().find(|b| matches!(&b.rhs, tdl::ir::Rhs::Prim(op, _) if op == "+")).unwrap();
    assert_eq!(p.binding(add)["rhs"]["args"][0]["ref"], "main/shared", "no capture");
    let f =
        ok(ok(Sim::new(&p, target())).step(&[("shared".to_string(), Lit::F32(3.0)), ("a".to_string(), Lit::F32(0.0))].into(), None, 0.1));
    assert_eq!(f.output("v").and_then(Val::f32), Some(6.0));

    let cloned = "(define-syntax both (syntax-rules () ((_ x) (+ (clone \"left\" x) (clone \"right\" x)))))";
    let p = ok(with(&Libs::new(), cloned, A, &format!("(both {LAG})")));
    let mut ids: Vec<_> = p.states.iter().map(|s| s.id.as_str()).collect();
    ids.sort();
    assert_eq!((lags(&p), ids), (2, vec!["main/v/left/k", "main/v/right/k"]));
    // `clone` covers a larger expression, and each copy needs its own key.
    let scaled = "(define-syntax both (syntax-rules () ((_ x) (+ (clone \"left\" (* 2.0 x)) x))))";
    assert_eq!(lags(&ok(with(&Libs::new(), scaled, A, &format!("(both {LAG})")))), 2);
    let same = "(define-syntax both (syntax-rules () ((_ x) (+ (clone \"k1\" x) (clone \"k1\" x)))))";
    fails(with(&Libs::new(), same, A, &format!("(both {LAG})")), "E122");
}

#[test]
fn diagnostics_show_the_call_site_and_the_template() {
    let lib = "(module lib)\n(define-syntax inner (syntax-rules () ((_ x) (+ x \"text\"))))\n(define-syntax outer (syntax-rules () ((_ x) (inner x))))\n(define-syntax bad-range (syntax-rules () ((_ x) (at [x] 4))))\n(define-syntax strict (syntax-rules () ((_ (x)) x)))\n(define-syntax loose (syntax-rules () ((_ x) (strict x))))";
    let l = libs(&[("lib", lib)]);
    let run = |body: &str| {
        let src = main("(use lib :as m)", "", body);
        (build(&src, &l, Budget::default()).expect_err("rejected"), src)
    };
    // A type error in a template: primary in the library, stack from the caller inwards.
    let (d, src) = run("(m/outer 1.0)");
    let at = d.primary.as_ref().unwrap();
    assert_eq!((d.code.as_str(), at.file.as_str(), slice(lib, at)), ("E210", "lib.tdl", "\"text\""));
    let stack: Vec<_> =
        d.macro_stack.iter().map(|s| (s.file.as_str(), if s.file == "test.tdl" { slice(&src, s) } else { slice(lib, s) })).collect();
    assert_eq!(stack, [("test.tdl", "(m/outer 1.0)"), ("lib.tdl", "(inner x)")]);
    // An error in the argument is reported where the caller wrote it.
    let (d, src) = run("(m/outer (+ 1.0 nope))");
    let at = d.primary.as_ref().unwrap();
    assert_eq!((d.code.as_str(), at.file.as_str(), slice(&src, at)), ("E201", "test.tdl", "nope"));
    // The same for an error found during elaboration, and for a failed match inside a template.
    let (d, src) = run("(m/bad-range 1.0)");
    let at = d.primary.as_ref().unwrap();
    assert_eq!((d.code.as_str(), slice(lib, at), slice(&src, &d.macro_stack[0])), ("E313", "(at [x] 4)", "(m/bad-range 1.0)"));
    let (d, src) = run("(m/loose 1.0)");
    let at = d.primary.as_ref().unwrap();
    assert_eq!((d.code.as_str(), slice(lib, at), slice(&src, &d.macro_stack[0])), ("E123", "(strict x)", "(m/loose 1.0)"));
    // A value built by a macro remembers both places.
    let p = ok(with(&l, &format!("(use lib :as m) {TWICE}"), A, "(twice a)"));
    let add = p.bindings.last().unwrap();
    assert_eq!((add.origin.stack.len(), add.path.as_str()), (1, "main/v/add"));
}

#[test]
fn expansion_is_deterministic() {
    let l = libs(&[("tdl.forms", &read("stdlib/tdl/forms.tdl")), ("tdl.workloads", &read("stdlib/tdl/workloads.tdl"))]);
    let src = read("examples/offline/workloads.tdl");
    let once = || {
        let m = ok(load("test.tdl", &src, &l, &Budget::default()));
        let forms: Vec<String> = m.order.iter().flat_map(|n| m.map[n].forms.iter().map(|f| f.print())).collect();
        (m.expansions, m.order.clone(), forms, ok(build(&src, &l, Budget::default())).canonical())
    };
    let first = once();
    assert!(first.0 > 3);
    assert_eq!(first.1, ["tdl.forms", "tdl.workloads", "examples.workloads"]);
    for _ in 0..5 {
        assert_eq!(once(), first);
    }
    // Layout and comments change positions only.
    let spaced = format!("; comment\n{}", src.replace(")\n", ")\n\n ; note\n"));
    assert_eq!(ok(build(&spaced, &l, Budget::default())).canonical(), first.3);
}

#[test]
fn modules_resolve_or_explain_why_not() {
    let l = libs(&[
        ("a", "(module a) (use b :as b) (def x 1.0)"),
        ("b", "(module b) (use a :as a) (def y 1.0)"),
        ("me", "(module me) (use me :as m)"),
        ("wrong", "(module right)"),
        ("empty", " ; nothing"),
        ("two", "(module two) (module three)"),
        ("base", "(module base) (def x 1.0) (defn f [[v F32]] F32 (+ v x))"),
        ("left", "(module left) (use base :as base) (def x 10.0) (defn f [[v F32]] F32 (base/f (+ v x)))"),
        ("right", "(module right) (use base :as base) (def x 100.0) (defn f [[v F32]] F32 (base/f (+ v x)))"),
        ("broken", "(module broken) (def x (+ 1.0 \"s\"))"),
    ]);
    for (defs, want, message) in [
        ("(use nowhere :as n)", "E104", "`nowhere` was not found"),
        ("(use a :as a)", "E104", "cyclic module import: t -> a -> b -> a"),
        ("(use me :as m)", "E104", "cyclic"),
        ("(use t :as self)", "E104", "cyclic"),
        ("(use wrong :as w)", "E104", "declares module `right`"),
        ("(use empty :as e)", "E103", "empty"),
        ("(use two :as w)", "E103", "exactly one module"),
        ("(use base :as m) (use left :as m)", "E202", "`m` is reserved or already used"),
        ("(use base :as td)", "E202", "reserved"),
        ("(use base :as p/q)", "E202", "reserved"),
        ("(use base)", "E103", "expected `(use name :as alias)`"),
        ("(use broken :as b)", "E210", ""),
        ("(def one 1.0) (def one 2.0)", "E202", "defined twice"),
        ("(def p/q 1.0)", "E202", "reserved"),
        ("(def let 1.0)", "E202", "reserved"),
    ] {
        let d = fails(with(&l, defs, "", "1.0"), want);
        assert!(d.message.contains(message), "{defs}: {}", d.message);
        assert!(d.primary.is_some(), "{defs}");
    }
    // Definitions with one name in several modules stay apart, and a shared module loads once.
    let uses = "(use left :as l) (use right :as r) (use base :as b) (def x 1000.0)";
    assert_eq!(value(with(&l, uses, "", "(+ (l/f x) (r/f 0.0) b/x)")), 1011.0 + 101.0 + 1.0);
    let m = ok(load("test.tdl", &main(uses, "", "1.0"), &l, &Budget::default()));
    assert_eq!(m.order, ["base", "left", "right", "t"]);
}

#[test]
fn names_of_other_modules_need_an_alias() {
    let l = libs(&[
        ("base", "(module base) (def x 1.0)"),
        (
            "lib",
            "(module lib) (use base :as base) (def shown 2.0) (deftype T F32) (define-syntax defhidden (syntax-rules () ((_) (def hidden 1.0)))) (defhidden) (define-syntax two (syntax-rules () ((_) 2.0)))",
        ),
    ]);
    let uses = "(use lib :as m)";
    assert_eq!(value(with(&l, uses, "", "m/shown")), 2.0);
    for body in [
        "shown",
        "(two)",
        "lib/shown",
        "m/absent",
        "(m/absent 1.0)",
        // Imports are not re-exported.
        "base/x",
        "m/base/x",
        // Introduced by a template of the other module.
        "m/hidden",
    ] {
        let d = fails(with(&l, uses, "", body), "E201");
        assert!(d.primary.is_some(), "{body}");
    }
    fails(with(&l, &format!("{uses} (defn f [[v T]] F32 v)"), "", "1.0"), "E210");
    ok(with(&l, &format!("{uses} (defn f [[v m/T]] F32 v)"), "", "(f 1.0)"));
    fails(with(&l, uses, "", "m/T"), "E210");
}
