use crate::common::*;
use std::collections::BTreeMap;
use tdl::expand::Budget;
use tdl::sim::{Sim, Val};

fn ex(n: &str) -> String {
    read(&format!("examples/{n}"))
}

#[test]
fn stage_compiles_in_source_order() {
    let p = ok(compile(&ex("offline/stage.tdl")));
    let ids: Vec<_> = p.bindings.iter().map(|b| b.path.as_str()).collect();
    assert_eq!(ids, ["main/source1", "main/scale1", "main/result1"]);
}

#[test]
fn cube_shares_one_envelope_and_computes_sizes() {
    let p = ok(compile(&ex("offline/cube.tdl")));
    assert_eq!(lags(&p), 1);
    assert_eq!(p.states[0].id, "main/e/env");
    let t = target();
    let mut s = ok(Sim::new(&p, t));
    let lag: serde_json::Value = serde_json::from_str(&read("tests/fixtures/lag.json")).unwrap();
    for row in lag["trace"].as_array().unwrap() {
        let f = ok(s.step(&inputs(&[("audio", row[0].as_f64().unwrap() as f32)]), None, 1.0 / 60.0));
        let y = f.output("glow").and_then(Val::f32).unwrap() as f64;
        assert!((y - row[1].as_f64().unwrap()).abs() <= 1e-6, "{y} {row}");
    }
}

#[test]
fn wall_has_twelve_stable_columns() {
    let p = ok(compile_with(&ex("offline/wall.tdl"), &BTreeMap::new(), "wall")).0;
    let boxes: Vec<_> = p.bindings.iter().filter(|b| b.path.ends_with("/mesh")).map(|b| b.path.clone()).collect();
    assert_eq!(boxes.len(), 12);
    assert_eq!(boxes[3], "wall/bars/i:3/mesh");
}

#[test]
fn rejected_programs_have_distinct_codes() {
    let chop = "[a CHOP]";
    for (params, body, want) in [
        ("", "(outputs :v nope)", "E201"),
        ("[x ()]", "(outputs :v x)", "E210"),
        ("[x (List)]", "(outputs :v x)", "E210"),
        (chop, "(let [p (td/nullCHOP :id \"x\" :inputs [a]) b (td/nullCHOP :id \"x\" :inputs [a])] (outputs :a p :b b))", "E202"),
        (chop, "(outputs :v (td/mathCHOP :id \"m\" :inputs [a] :gian 2.0))", "E302"),
        (chop, "(outputs :v (td/mathCHOP :id \"m\" :inputs [a] :gain \"x\"))", "E210"),
        (chop, "(outputs :v (td/imaginaryCHOP :id \"m\"))", "E301"),
        ("[s SOP]", "(outputs :v (td/mathCHOP :id \"m\" :inputs [s]))", "E320"),
        (chop, "(outputs :v a :v a)", "E202"),
        ("[n (Signal F32)]", "(outputs :v (for [i (range n) :key i] i))", "E221"),
        ("[n (Signal F32)]", "(outputs :v (if n 1.0 2.0))", "E210"),
        ("", "(outputs :v (/ 1.0 0.0))", "E212"),
        (
            "[n (Signal F32)]",
            "(outputs :v (+ (lag n :key \"k\" :attack (seconds 0.1) :release (seconds 0.1)) (lag n :key \"k\" :attack (seconds 0.1) :release (seconds 0.1))))",
            "E223",
        ),
        ("[n (Signal F32)]", "(outputs :v (lag n :key \"k\" :attack (seconds -0.1) :release (seconds 0.1)))", "E210"),
        ("[n (Signal F32)]", "(let [x n x n] (outputs :v x))", "E202"),
    ] {
        let r = patch(params, body);
        let got = match &r {
            Ok(p) => format!("accepted\n{}", p.listing()),
            Err(d) => d.code.clone(),
        };
        assert_eq!(got, want, "{body}\n{:?}", r.err().map(|d| d.message));
    }
    for (src, want) in [
        ("(module t) (defpatch main [] (outputs :v 1.0)", "E102"),
        ("(module t) (defn f [[x F32]] F32 (f x)) (defpatch main [] (outputs :v (f 1.0)))", "E222"),
        ("(module t) (defn f [[x F32]] F32 (g x)) (defn g [[x F32]] F32 (f x)) (defpatch main [] (outputs :v 1.0))", "E222"),
        ("(module t) (defpatch main [] (outputs :v 1e999))", "E102"),
    ] {
        assert_eq!(code(compile(src)), want, "{src}");
    }
}

#[test]
fn static_if_types_both_branches_but_elaborates_one() {
    let p = ok(patch(
        "[a (Signal F32)]",
        "(let [x (if true a (lag a :key \"dead\" :attack (seconds 0.1) :release (seconds 0.1)))] (outputs :v x))",
    ));
    assert_eq!(p.states.len(), 0);
    assert_eq!(code(patch("[a (Signal F32)]", "(outputs :v (if true a \"no\"))")), "E210");
}

#[test]
fn echo_commits_simultaneously_and_cross_state_swap_is_simultaneous() {
    let p = ok(patch(
        "",
        "(state a (Signal F32) :init 1.0 :clock :frame :key \"a\") (state b (Signal F32) :init 0.0 :clock :frame :key \"b\")
      (let [na (* 0.5 (prev b)) nb (* 0.5 (prev a))] (next a na) (next b nb) (outputs :a na :b nb))",
    ));
    let mut s = ok(Sim::new(&p, target()));
    let f = ok(s.step(&BTreeMap::new(), None, 1.0 / 60.0));
    assert_eq!((f.output("a").unwrap().f32(), f.output("b").unwrap().f32()), (Some(0.0), Some(0.5)));
    let text = format!("(module e)\n{}", ex("fragments/echo.fragment.tdl"));
    let p = ok(compile_with(&text, &BTreeMap::new(), "echo")).0;
    assert_eq!(p.states[0].id, "echo/echo");
}

#[test]
fn named_calls_have_distinct_stable_states() {
    let env = "(defn envelope [[a (Signal F32)]] (Signal F32) (lag a :key \"env\" :attack (seconds 0.1) :release (seconds 0.1)))";
    let f = |body: &str| ok(compile(&format!("(module t) {env} (defpatch main [[a (Signal F32)] [b (Signal F32)]] {body})")));
    let ids = |p: &tdl::ir::Program| {
        let mut v: Vec<_> = p.states.iter().map(|s| s.id.clone()).collect();
        v.sort();
        v
    };
    let p = f("(let [leftEnv (envelope a) rightEnv (envelope b)] (outputs :l leftEnv :r rightEnv))");
    let q = f("(let [rightEnv (envelope b) leftEnv (envelope a)] (outputs :l leftEnv :r rightEnv))");
    assert_eq!(ids(&p), ["main/leftEnv/env", "main/rightEnv/env"]);
    assert_eq!(ids(&p), ids(&q));
}

#[test]
fn twice_shares_the_argument_without_capture() {
    let mac = ex("fragments/twice.fragment.tdl");
    let p = ok(compile(&format!(
        "(module t) {mac} (defpatch main [[shared (Signal F32)]] (outputs :v (twice (+ shared (lag shared :key \"k\" :attack (seconds 0.1) :release (seconds 0.1))))))"
    )));
    assert_eq!(lags(&p), 1);
    let mut s = ok(Sim::new(&p, target()));
    let f = ok(s.step(&inputs(&[("shared", 0.0)]), None, 1.0 / 60.0));
    assert_eq!(f.output("v").unwrap().f32(), Some(0.0));
    let bad = "(define-syntax dup (syntax-rules () ((_ x) (+ x x))))";
    let e = code(compile(&format!(
        "(module t) {bad} (defpatch main [[a (Signal F32)]] (outputs :v (dup (lag a :key \"k\" :attack (seconds 0.1) :release (seconds 0.1)))))"
    )));
    assert_eq!(e, "E122");
}

#[test]
fn hygiene_nested_ellipsis_literals_and_shadowing() {
    let src = "(module t)
(define-syntax my-let (syntax-rules () ((_ ((n v) ...) body) (let [(n v) ...] body))))
(define-syntax sums (syntax-rules () ((_ (a b ...) ...) [(+ a b ...) ...])))
(define-syntax arrow (syntax-rules (to) ((_ a to b) (- b a)) ((_ a x b) 99.0)))
(define-syntax swap-sub (syntax-rules () ((_ a b) (let [t a u b] (- u t)))))
(defpatch main []
  (let [t 1.0 u 5.0]
    (outputs :a (my-let ((x 1.0) (y 2.0)) (+ x y))
             :b (sums (1.0 2.0) (3.0 4.0 5.0))
             :c (arrow 1.0 to 3.0)
             :d (swap-sub t u)
             :e (let [to 0.0] (arrow 1.0 to 3.0)))))";
    let p = ok(compile(src));
    let o: BTreeMap<_, _> = p.outputs.iter().map(|(k, _)| (k.clone(), p.canonical()["outputs"].clone())).collect();
    let v = &o["a"];
    assert_eq!(v[0][1], 3.0);
    assert_eq!(v[2][1], 2.0);
    assert_eq!(v[3][1], 4.0);
    assert_eq!(v[4][1], 99.0, "a caller binding of a literal must not match it");
    assert_eq!(
        code(compile("(module t) (define-syntax l (syntax-rules () ((_ x) (l x)))) (defpatch main [] (outputs :v (l 1.0)))")),
        "E121"
    );
}

#[test]
fn unordered_effects_conflict() {
    let r = patch(
        "[a CHOP]",
        "(let [x (td/oscoutCHOP :id \"x\" :inputs [a] :netaddress \"h\" :port 1) y (td/oscoutCHOP :id \"y\" :inputs [a] :netaddress \"h\" :port 1)] (outputs :x x :y y))",
    );
    assert_eq!(code(r), "E452");
}

#[test]
fn instantaneous_cycle_next_to_a_delayed_edge() {
    let r = patch("[ext TOP]", "(outputs :v (rec [[a TOP] (cross ext b :amount 0.5) [b TOP] (cross a a :amount 0.5)] b))");
    assert_eq!(code(r), "E410");
}

#[test]
fn a_data_file_stands_for_what_it_holds() {
    struct Files(BTreeMap<String, String>);
    impl tdl::expand::Sources for Files {
        fn module(&self, _: &str) -> Option<(String, String)> {
            None
        }
        fn data(&self, path: &str) -> tdl::diag::Res<(String, String)> {
            let text = self.0.get(path).ok_or_else(|| tdl::diag::Diagnostic::error("E104", "no such file"))?;
            Ok((path.into(), text.clone()))
        }
    }
    let with = |json: &str, body: &str| {
        let sources = Files(BTreeMap::from([("d.json".to_string(), json.to_string()), ("t.txt".to_string(), "a\n\"b\" \t".to_string())]));
        let text = format!("(module t)\n(def data (asset-data \"d.json\"))\n(defpatch main [] (outputs :v {body}))");
        let job = tdl::compiler::Job {
            file: "t.tdl",
            text: &text,
            sources: &sources,
            patch: "main",
            target: target(),
            budget: Budget { nodes: 200, ..Budget::default() },
            strict: false,
        };
        job.logical().map(|l| (l.program.canonical(), l.files))
    };
    let rows = r#"[{"name": "one", "gain": 0.5, "on": true, "n": 3}, {"name": "two", "gain": 1700000000.125, "on": false, "n": 4}]"#;
    let written = "[{:name \"one\" :gain 0.5 :on true :n 3} {:name \"two\" :gain 1700000000.125 :on false :n 4}]";
    let each = |list: &str| {
        format!(
            "(separate-ports (for [r {list} :key (get r :name)] (td/constantCHOP :id (get r :name) :const0name (get r :name) :const0value (get r :gain))))"
        )
    };
    let (a, files) = ok(with(rows, &each("data")));
    // The same program as with the values written out, and the file belongs to the build.
    assert_eq!(a, ok(with(rows, &each(written))).0);
    assert_eq!(files["d.json"], tdl::canon::sha256_hex(rows.as_bytes()));
    let (text, _) = ok(with(rows, "(td/textTOP :id \"t\" :text (asset-data \"t.txt\"))"));
    assert!(text.to_string().contains(r#"a\n\"b\" \t"#), "{text}");
    // A record gives the parameters of an operator.
    let (p, _) = ok(with(r#"{"const0name": "x", "const0value": 2.5}"#, "(td/constantCHOP :id \"c\" :pars data)"));
    assert_eq!(p, ok(with("0", "(td/constantCHOP :id \"c\" :pars {:const0name \"x\" :const0value 2.5})")).0);
    for (json, body, want) in [
        ("{", "(td/nullTOP :id \"a\")", "E101"),
        ("null", "(td/nullTOP :id \"a\")", "E101"),
        (&*format!("[{}]", vec!["1"; 300].join(",")), "(td/nullTOP :id \"a\")", "E121"),
        (r#"{"gian": 1.0}"#, "(td/constantCHOP :id \"c\" :pars data)", "E302"),
        ("3", "(td/constantCHOP :id \"c\" :pars data)", "E210"),
        ("0", "(td/textTOP :id \"t\" :text (asset-data \"none.txt\"))", "E104"),
        ("0", "(td/textTOP :id \"t\" :text (asset-data 1))", "E103"),
    ] {
        assert_eq!(code(with(json, body)), want, "{json} {body}");
    }
}
