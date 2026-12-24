//! Scalar language semantics (A4). `Oracle` is a separate evaluator over its own syntax tree. It shares no
//! code with the compiler. All traces are results of the CPU model, not of TouchDesigner.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::ir::{Program, Rhs};
use tdl::lower::Level;
use tdl::scalar::Lit;
use tdl::sim::{Frame, Sim, Val};

const DT: f64 = 1.0 / 60.0;

fn inputs(kv: &[(&str, f32)]) -> BTreeMap<String, Lit> {
    kv.iter().map(|(k, v)| (k.to_string(), Lit::F32(*v))).collect()
}

fn run(p: &Program, kv: &[(&str, f32)]) -> Frame {
    ok(ok(Sim::new(p, target())).step(&inputs(kv), None, DT))
}

/// Value of the single output `v` of a patch without inputs.
fn constant(body: &str) -> Lit {
    let p = ok(patch("", &format!("(outputs :v {body})")));
    match run(&p, &[]).output("v") {
        Some(Val::Lit(l)) => l.clone(),
        v => panic!("{body}: {v:?}"),
    }
}

fn rejected(params: &str, body: &str) -> String {
    match patch(params, &format!("(outputs :v {body})")) {
        Ok(p) => panic!("{body} was accepted\n{}", p.listing()),
        Err(d) => d.code.clone(),
    }
}

// ---------------------------------------------------------------- independent evaluator

#[derive(Clone, Debug)]
enum E {
    Lit(f32),
    In(usize),
    /// Index into the enclosing `let` bindings, modulo their number.
    Var(usize),
    Many(&'static str, Vec<E>),
    Two(&'static str, Box<E>, Box<E>),
    One(&'static str, Box<E>),
    Clamp(Box<E>, f32, f32),
    Select(Box<C>, Box<E>, Box<E>),
    Let(Box<E>, Box<E>),
    /// `sq`: `(* x x)`; the argument must be evaluated once.
    Square(Box<E>),
}

#[derive(Clone, Debug)]
enum C {
    Cmp(&'static str, E, E),
    Both(&'static str, Box<C>, Box<C>),
    Not(Box<C>),
}

#[derive(Debug, PartialEq)]
struct Rejected;

/// Value and whether it depends on an input.
type Out<T> = Result<(T, bool), Rejected>;

#[derive(Default)]
struct Oracle {
    inputs: [f32; 3],
    env: Vec<(f32, bool)>,
    /// Number of operations that depend on an input.
    ops: usize,
    text_names: usize,
}

impl Oracle {
    /// One operation in binary64, rounded once to binary32.
    fn op(&mut self, exact: f64, live: bool) -> Out<f32> {
        self.done(exact as f32, live)
    }

    fn done(&mut self, r: f32, live: bool) -> Out<f32> {
        if live {
            self.ops += 1;
        } else if !r.is_finite() {
            return Err(Rejected);
        }
        Ok((r, live))
    }

    fn two(&mut self, op: &str, (a, la): (f32, bool), (b, lb): (f32, bool)) -> Out<f32> {
        let live = la || lb;
        let (x, y) = (a as f64, b as f64);
        match op {
            "+" => self.op(x + y, live),
            "-" => self.op(x - y, live),
            "*" => self.op(x * y, live),
            "/" if !lb && b == 0.0 => Err(Rejected),
            "/" => self.op(x / y, live),
            // The second operand wins unless the first one is strictly better.
            "min" => self.done(if x < y { a } else { b }, live),
            "max" => self.done(if x > y { a } else { b }, live),
            _ => unreachable!(),
        }
    }

    fn eval(&mut self, e: &E) -> Out<f32> {
        Ok(match e {
            E::Lit(x) => (*x, false),
            E::In(i) => (self.inputs[*i], true),
            E::Var(i) => match self.env.len() {
                0 => (self.inputs[0], true),
                n => self.env[i % n],
            },
            E::Many(op, v) => {
                let v = v.iter().map(|x| self.eval(x)).collect::<Result<Vec<_>, _>>()?;
                let mut acc = v[0];
                for x in &v[1..] {
                    acc = self.two(op, acc, *x)?;
                }
                acc
            }
            E::Two(op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                self.two(op, a, b)?
            }
            E::One(op, a) => {
                let (a, live) = self.eval(a)?;
                let r = match *op {
                    "-" => f32::from_bits(a.to_bits() ^ (1 << 31)),
                    "abs" => f32::from_bits(a.to_bits() & !(1 << 31)),
                    "floor" => (a as f64).floor() as f32,
                    "sqrt" => (a as f64).sqrt() as f32,
                    _ => unreachable!(),
                };
                self.done(r, live)?
            }
            E::Clamp(a, lo, hi) => {
                let (a, live) = self.eval(a)?;
                self.done(
                    if a < *lo {
                        *lo
                    } else if a > *hi {
                        *hi
                    } else {
                        a
                    },
                    live,
                )?
            }
            E::Select(c, a, b) => {
                let ((c, lc), (a, la), (b, lb)) = (self.cond(c)?, self.eval(a)?, self.eval(b)?);
                self.done(if c { a } else { b }, lc || la || lb)?
            }
            E::Let(a, b) => {
                let a = self.eval(a)?;
                self.env.push(a);
                let r = self.eval(b);
                self.env.pop();
                r?
            }
            E::Square(a) => {
                let a = self.eval(a)?;
                self.two("*", a, a)?
            }
        })
    }

    fn cond(&mut self, c: &C) -> Out<bool> {
        let (r, live) = match c {
            C::Cmp(op, a, b) => {
                let ((a, la), (b, lb)) = (self.eval(a)?, self.eval(b)?);
                let r = match *op {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    ">=" => a >= b,
                    "=" => a == b,
                    _ => a != b,
                };
                (r, la || lb)
            }
            C::Both(op, a, b) => {
                let ((a, la), (b, lb)) = (self.cond(a)?, self.cond(b)?);
                (if *op == "and" { a && b } else { a || b }, la || lb)
            }
            C::Not(a) => {
                let (a, l) = self.cond(a)?;
                (!a, l)
            }
        };
        self.ops += usize::from(live);
        Ok((r, live))
    }

    /// Source text. Every binder gets its own name.
    fn print(&mut self, e: &E, names: &mut Vec<String>) -> String {
        match e {
            E::Lit(x) => format!("{x:?}"),
            E::In(i) => format!("x{i}"),
            E::Var(_) if names.is_empty() => "x0".into(),
            E::Var(i) => names[i % names.len()].clone(),
            E::Many(op, v) => format!("({op} {})", v.iter().map(|x| self.print(x, names)).collect::<Vec<_>>().join(" ")),
            E::Two(op, a, b) => format!("({op} {} {})", self.print(a, names), self.print(b, names)),
            E::One(op, a) => format!("({op} {})", self.print(a, names)),
            E::Clamp(a, lo, hi) => format!("(clamp {} {lo:?} {hi:?})", self.print(a, names)),
            E::Select(c, a, b) => format!("(select {} {} {})", self.print_cond(c, names), self.print(a, names), self.print(b, names)),
            E::Let(a, b) => {
                let a = self.print(a, names);
                self.text_names += 1;
                let name = format!("v{}", self.text_names);
                names.push(name.clone());
                let b = self.print(b, names);
                names.pop();
                format!("(let [{name} {a}] {b})")
            }
            E::Square(a) => format!("(sq {})", self.print(a, names)),
        }
    }

    fn print_cond(&mut self, c: &C, names: &mut Vec<String>) -> String {
        match c {
            C::Cmp(op, a, b) => format!("({op} {} {})", self.print(a, names), self.print(b, names)),
            C::Both(op, a, b) => format!("({op} {} {})", self.print_cond(a, names), self.print_cond(b, names)),
            C::Not(a) => format!("(not {})", self.print_cond(a, names)),
        }
    }
}

const VALUES: [f32; 16] = [0.0, -0.0, 0.1, 0.2, 0.3, 0.7, 1.0, -1.0, 2.2, -3.3, 1e7, 16777216.0, 1e-7, 1e30, -1e30, 0.33333334];

fn number() -> impl Strategy<Value = f32> {
    prop_oneof![proptest::sample::select(&VALUES[..]), (-1000i32..1000).prop_map(|i| i as f32 / 64.0)]
}

fn expression() -> impl Strategy<Value = E> {
    let leaf =
        prop_oneof![number().prop_map(E::Lit), (0usize..3).prop_map(E::In), (0usize..3).prop_map(E::In), (0usize..6).prop_map(E::Var)];
    leaf.prop_recursive(5, 40, 4, |x| {
        let b = |x: &BoxedStrategy<E>| x.clone().prop_map(Box::new);
        let x = x.boxed();
        let cmp = (proptest::sample::select(&["<", "<=", ">", ">=", "=", "not="][..]), x.clone(), x.clone()).prop_map(|(o, p, q)| C::Cmp(o, p, q));
        let cond = cmp.prop_recursive(2, 4, 2, |c| {
            prop_oneof![
                (proptest::sample::select(&["and", "or"][..]), c.clone(), c.clone()).prop_map(|(o, p, q)| C::Both(o, Box::new(p), Box::new(q))),
                c.prop_map(|p| C::Not(Box::new(p)))
            ]
        });
        prop_oneof![
            3 => (proptest::sample::select(&["+", "*", "min", "max"][..]), proptest::collection::vec(x.clone(), 2..5)).prop_map(|(o, v)| E::Many(o, v)),
            2 => (proptest::sample::select(&["-", "/"][..]), b(&x), b(&x)).prop_map(|(o, p, q)| E::Two(o, p, q)),
            2 => (proptest::sample::select(&["-", "abs", "floor", "sqrt"][..]), b(&x)).prop_map(|(o, p)| E::One(o, p)),
            1 => (b(&x), number(), number()).prop_map(|(p, l, h)| E::Clamp(p, l.min(h), l.max(h))),
            1 => (cond, b(&x), b(&x)).prop_map(|(c, p, q)| E::Select(Box::new(c), p, q)),
            3 => (b(&x), b(&x)).prop_map(|(p, q)| E::Let(p, q)),
            1 => b(&x).prop_map(E::Square),
        ]
    })
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

const HEAD: &str = "(module t)\n(defn sq [[x (Signal F32)]] (Signal F32) (* x x))\n(defpatch main [[x0 (Signal F32)] [x1 (Signal F32)] [x2 (Signal F32)]]\n";

proptest! {
    // `PROPTEST_CASES` extends the run.
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(3000), ..ProptestConfig::default() })]

    /// Same value in every bit, same rejections, and one binding per evaluated operation.
    #[test]
    fn simulator_matches_the_independent_evaluator(e in expression(), i in [number(), number(), number()]) {
        let text = format!("{HEAD} (outputs :v {}))", Oracle::default().print(&e, &mut vec![]));
        let mut o = Oracle { inputs: i, ..Default::default() };
        let want = o.eval(&e);
        match (compile(&text), want) {
            (Err(d), Err(Rejected)) => prop_assert_eq!(&d.code, "E212", "{}", text),
            (Err(d), Ok(_)) => prop_assert!(false, "{d}\n{text}"),
            (Ok(_), Err(Rejected)) => prop_assert!(false, "accepted\n{text}"),
            (Ok(p), Ok((want, _))) => {
                let f = run(&p, &[("x0", i[0]), ("x1", i[1]), ("x2", i[2])]);
                let got = f.output("v").and_then(Val::f32);
                prop_assert!(got.is_some_and(|g| same(g, want)), "{got:?} instead of {want:?}\n{text}");
                prop_assert_eq!(p.bindings.len(), 3 + o.ops, "every operation is evaluated once\n{}\n{}", text, p.listing());
                // Another legal evaluation order gives the same trace.
                let mut s = ok(Sim::new(&p, target()));
                ok(s.permute(|i| (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
                let g = ok(s.step(&inputs(&[("x0", i[0]), ("x1", i[1]), ("x2", i[2])]), None, DT));
                prop_assert_eq!(format!("{:?}", g.values), format!("{:?}", f.values));
            }
        }
    }

    /// Int is exact 64-bit arithmetic. Wide integers decide what overflows.
    #[test]
    fn static_integers_are_exact_or_rejected(a in any::<i64>(), b in any::<i64>(), c in -20i64..20, d in -20i64..20) {
        for (x, y) in [(a, b), (a, c), (c, d), (i64::MIN, c), (i64::MAX, d)] {
            let (p, q) = (x as i128, y as i128);
            // Division rounds so that the remainder is never negative.
            let rem = if q == 0 { 0 } else { ((p % q) + q.abs()) % q.abs() };
            let quotient = if q == 0 { 0 } else { (p - rem) / q };
            for (op, want) in [("+", p + q), ("-", p - q), ("*", p * q), ("/", quotient), ("mod", rem), ("min", p.min(q)), ("max", p.max(q))] {
                let text = format!("(module t) (defpatch main [] (outputs :v ({op} {x} {y})))");
                let want = i64::try_from(want).ok().filter(|_| q != 0 || !matches!(op, "/" | "mod"));
                match (compile(&text), want) {
                    (Ok(p), Some(w)) => prop_assert_eq!(p.canonical()["outputs"][0][1].as_i64(), Some(w), "{}", text),
                    (Err(d), None) => prop_assert_eq!(&d.code, "E212", "{}", text),
                    (r, w) => prop_assert!(false, "{text}: {:?} instead of {w:?}", r.map(|p| p.listing())),
                }
            }
        }
    }
}

// ---------------------------------------------------------------- numbers, units, data

#[test]
fn every_operation_rounds_to_f32_and_folds_from_the_left() {
    // 2^24 + 1 + 1: each step rounds back, a single final rounding would give 2^24 + 2.
    assert_eq!(constant("(+ 16777216.0 1.0 1.0)"), Lit::F32(16777216.0));
    assert_eq!(constant("(+ 1.0 1.0 16777216.0)"), Lit::F32(16777218.0));
    assert_eq!(constant("(* 1e30 1e-30 1e30)"), Lit::F32(((1e30f32 * 1e-30f32) as f64 * 1e30f32 as f64) as f32));
    assert_eq!(rejected("", "(* 1e30 1e30 1e-30)"), "E212");
    let p = ok(patch("[x (Signal F32)]", "(outputs :l (+ x 1.0 1.0) :r (+ x (+ 1.0 1.0)) :m (* x 1e30 1e-30))"));
    let f = run(&p, &[("x", 16777216.0)]);
    assert_eq!((f.output("l").unwrap().f32(), f.output("r").unwrap().f32()), (Some(16777216.0), Some(16777218.0)));
    let f = run(&p, &[("x", 1e30)]);
    assert_eq!(f.output("m").unwrap().f32(), Some(f32::INFINITY), "a dynamic overflow stays visible");
    // The sign of zero survives.
    let sign = |e: &str| if let Lit::F32(x) = constant(e) { x.is_sign_negative() } else { panic!("{e}") };
    assert_eq!([sign("(+ -0.0 -0.0)"), sign("(+ -0.0 0.0)"), sign("(* -1.0 0.0)"), sign("(- 0.0)")], [true, false, true, true]);
    // F64 keeps its own precision until an explicit conversion.
    assert_eq!(constant("(f32 (+ (f64 16777216) 1.0 1.0))"), Lit::F32(16777218.0));
    assert_eq!(rejected("", "(+ (f64 1) (f32 1))"), "E210");
}

#[test]
fn literals_take_the_expected_type_and_report_lost_digits() {
    assert_eq!(constant("(+ 0.1 0.2)"), Lit::F32(0.1f32 + 0.2f32));
    assert_eq!(constant("(+ (f64 0) 0.1)"), Lit::F64(0.1));
    assert_eq!(constant("(+ 1 2)"), Lit::Int(3));
    assert_eq!(constant("(+ 1.5 2)"), Lit::F32(3.5));
    assert_eq!(rejected("", "(+ 1.5 16777217)"), "E212");
    assert_eq!(rejected("", "(+ 1.5 1e39)"), "E212");
    assert_eq!(rejected("", "(+ 1.5 1e-60)"), "E212");
    let lost = |v: &str| {
        let w = ok(compile_with(&format!("(module t) (defpatch main [] (outputs :v {v}))"), &BTreeMap::new(), "main")).1;
        w.iter().map(|d| d.code.clone()).collect::<Vec<_>>()
    };
    assert_eq!(lost("(+ 0.1 2.2)"), [""; 0]);
    assert_eq!(lost("(+ 0.1 0.123456789012)"), ["W212"]);
    assert_eq!(lost("(+ (f64 1) 0.123456789012)"), [""; 0]);
}

#[test]
fn integer_overflow_and_division_by_zero_are_errors() {
    for e in [
        "(+ 9223372036854775807 1)",
        "(- -9223372036854775808)",
        "(* 4294967296 4294967296)",
        "(abs -9223372036854775808)",
        "(/ 1 0)",
        "(mod 1 0)",
        "(/ 1.0 0.0)",
        "(int 1e19)",
        "(sqrt -1.0)",
    ] {
        assert_eq!(rejected("", e), "E212", "{e}");
    }
    // The divisor is known when the graph is built, so the dividend does not matter.
    for e in ["(/ x 0.0)", "(/ x -0.0)", "(let [z (- 1.0 1.0)] (/ x z))", "(clamp x 1.0 0.0)", "(let [lo 1.0] (clamp x lo 0.0))"] {
        assert_eq!(rejected("[x (Signal F32)]", e), "E212", "{e}");
    }
    // A dynamic divisor follows IEEE 754 in the model.
    let p = ok(patch("[x (Signal F32)]", "(outputs :v (/ 1.0 x))"));
    assert_eq!(run(&p, &[("x", 0.0)]).output("v").unwrap().f32(), Some(f32::INFINITY));
    assert_eq!((constant("(/ -7 2)"), constant("(mod -7 2)")), (Lit::Int(-4), Lit::Int(1)));
}

#[test]
fn units_do_not_mix() {
    for e in [
        "(+ (seconds 1.0) (frames 1.0))",
        "(- (degrees 1.0) (cycles 1.0))",
        "(+ (seconds 1.0) 1.0)",
        "(* (seconds 1.0) (seconds 1.0))",
        "(max (hz 1.0) (seconds 1.0))",
        "(< (degrees 1.0) (radians 1.0))",
        "(= (seconds 1.0) 1.0)",
        "(sin-deg (cycles 0.25))",
        "(to-seconds (hz 1.0))",
        "(to-seconds (frames 30.0))",
        "(to-cycles (seconds 1.0))",
        "(to-seconds (frames 30.0) :rate (seconds 1.0))",
        "(magnitude 1.0)",
        "(select true (seconds 1.0) (hz 1.0))",
    ] {
        assert_eq!(rejected("", e), "E210", "{e}");
    }
    for u in ["frames", "hz", "samples", "cycles"] {
        let e = format!("(lag x :key \"k\" :attack ({u} 1.0) :release (seconds 1.0))");
        assert_eq!(rejected("[x (Signal F32)]", &e), "E210", "{e}");
        // The unit of a native parameter must be confirmed by the adapter.
        assert_eq!(rejected("[a CHOP]", &format!("(td/lagCHOP :id \"l\" :inputs [a] :lag1 ({u} 1.0))")), "E210");
    }
    ok(patch("[a CHOP]", "(outputs :v (td/lagCHOP :id \"l\" :inputs [a] :lag1 (seconds 1.0)))"));
    assert_eq!(rejected("[a CHOP]", "(td/mathCHOP :id \"l\" :inputs [a] :gain (seconds 1.0))"), "E210");
    for (e, want) in [
        ("(magnitude (+ (seconds 1.0) (seconds 0.5)))", 1.5),
        ("(magnitude (* (seconds 2.0) 0.25))", 0.5),
        ("(magnitude (to-seconds (frames 30.0) :rate (hz 60.0)))", 0.5),
        ("(magnitude (to-seconds (samples 48000.0) :rate (hz 48000.0)))", 1.0),
        ("(magnitude (to-degrees (cycles 0.25)))", 90.0),
        ("(magnitude (to-cycles (degrees 180.0)))", 0.5),
        ("(sin-deg (degrees 90.0))", 1.0),
        ("(sin-cycle 0.25)", 1.0),
        ("(cos-cycle (to-cycles (degrees 180.0)))", -1.0),
    ] {
        assert_eq!(constant(e), Lit::F32(want), "{e}");
    }
    assert_eq!(rejected("", "(to-seconds (frames 1.0) :rate (hz 0.0))"), "E313");
}

#[test]
fn time_domains_need_an_explicit_resample() {
    let p = "[a (Signal F32 :audio)] [f (Signal F32)]";
    for e in [
        "(+ a f)",
        "(select (> f 0.0) a a)",
        "(lag a :key \"k\" :attack (seconds 0.1) :release (seconds 0.1))",
        "(resample a)",
        "(+ f (resample a :to :frame :policy :guess))",
    ] {
        assert_eq!(rejected(p, e), "E210", "{e}");
    }
    let q = ok(patch(p, "(outputs :v (+ f (resample a :to :frame :policy :hold)))"));
    assert_eq!(run(&q, &[("a", 0.25), ("f", 1.0)]).output("v").unwrap().f32(), Some(1.25));
    // Averaging needs a buffer, which the model does not have.
    let q = ok(patch(p, "(outputs :v (+ f (resample a :to :frame :policy :mean)))"));
    assert!(matches!(run(&q, &[("a", 0.25), ("f", 1.0)]).output("v"), Some(Val::Unsupported(_))));
}

#[test]
fn vectors_records_and_joins() {
    assert_eq!(constant("(at (vec 1.0 2.0 3.0) 2)"), Lit::F32(3.0));
    assert_eq!(constant("(get {:a 1 :b {:c 7}} :a)"), Lit::Int(1));
    assert_eq!(constant("(get (get {:a 1 :b {:c 7}} :b) :c)"), Lit::Int(7));
    assert_eq!(rejected("", "(get {:amount 1} :amuont)"), "E201");
    assert_eq!(rejected("", "(at [1 2] 2)"), "E313");
    assert_eq!(rejected("", "(at [1 2] -1)"), "E313");
    assert_eq!(rejected("[i (Signal Int)]", "(at [1 2] i)"), "E221");
    assert_eq!(rejected("", "[1 \"a\"]"), "E210");
    let f = |t: &str, v: &str| compile(&format!("(module t) (defn f [[v {t}]] F32 1.0) (defpatch main [] (outputs :v (f {v})))"));
    ok(f("(Vec 2 F32)", "[1 2]"));
    assert_eq!(code(f("(Vec 2 F32)", "[1 2 3]")), "E210");
    assert_eq!(code(f("(Vec 2 F32)", "(vec 1.0 2.0 3.0)")), "E210");
    ok(f("{:a F32}", "{:a 1 :extra 2}"));
    assert_eq!(code(f("{:a F32}", "{:b 1}")), "E210");
    // A static and a dynamic branch join to a signal. Two concrete operators join to their family.
    let p = ok(patch(
        "[x (Signal F32)] [a CHOP]",
        "(outputs :v (if false x 2.0) :o (if true (td/nullCHOP :id \"n\" :inputs [a]) (td/mathCHOP :id \"m\" :inputs [a])))",
    ));
    assert_eq!(p.bindings.iter().filter(|b| matches!(b.rhs, Rhs::Native(_))).count(), 1);
    assert_eq!(run(&p, &[("x", 1.0), ("a", 0.0)]).output("v").unwrap().f32(), Some(2.0));
    assert_eq!(rejected("[a CHOP] [t TOP]", "(td/nullCHOP :id \"n\" :inputs [(if false a t)])"), "E320");
}

#[test]
fn select_keeps_both_branches_and_if_keeps_one() {
    let lag = |k: &str| format!("(lag x :key \"{k}\" :attack (seconds 0.1) :release (seconds 0.1))");
    let p = ok(patch("[x (Signal F32)] [m (Signal Bool)]", &format!("(outputs :v (select m {} {}))", lag("a"), lag("b"))));
    assert_eq!(p.states.len(), 2);
    let mut s = ok(Sim::new(&p, target()));
    let step = |s: &mut Sim, m: bool| ok(s.step(&BTreeMap::from([("x".into(), Lit::F32(1.0)), ("m".into(), Lit::Bool(m))]), None, DT));
    step(&mut s, true);
    assert_eq!(s.export().len(), 2, "the branch that is not selected still advances");
    let p = ok(patch("[x (Signal F32)]", &format!("(outputs :v (if (< 1 2) {} {}))", lag("a"), lag("b"))));
    assert_eq!(p.states.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["main/a"]);
    assert_eq!(rejected("[m (Signal Bool)]", "(if m 1.0 2.0)"), "E210");
    assert_eq!(rejected("[x (Signal F32)]", "(select true x \"no\")"), "E210");
}

// ---------------------------------------------------------------- evaluation order and demand

fn trace(p: &Program) -> Vec<&str> {
    p.bindings.iter().map(|b| b.path.as_str()).collect()
}

#[test]
fn arguments_are_evaluated_once_from_left_to_right() {
    let ops = "(td/constantCHOP :id \"p\") (td/constantCHOP :id \"q\") (td/constantCHOP :id \"r\")";
    let f = "(defn pick [[a CHOP] [b CHOP] [c CHOP]] CHOP (td/mathCHOP :id \"m\" :inputs [c c a]))";
    let p = ok(compile(&format!("(module t) {f} (defpatch main [] (outputs :v (pick {ops})))")));
    assert_eq!(trace(&p), ["main/p", "main/q", "main/r", "main/v/m"]);
    let p = ok(patch(
        "",
        "(let [b (td/constantCHOP :id \"p\") a (td/constantCHOP :id \"q\")] (outputs :z a :y (td/nullCHOP :id \"n\" :inputs [b]) :x a))",
    ));
    assert_eq!(trace(&p), ["main/p", "main/q", "main/n"]);
    // A pipeline source and a lambda argument are evaluated once.
    let p = ok(patch("[x (Signal F32)]", "(outputs :v (-> (abs x) (+ 1.0) (* 2.0)) :w (map (fn [y] (* y y)) [(neg x)]))"));
    let count = |op: &str| p.bindings.iter().filter(|b| matches!(&b.rhs, Rhs::Prim(o, _) if o == op)).count();
    assert_eq!((count("abs"), count("neg"), count("*")), (1, 1, 2));
    // Two calls that look alike stay separate: sharing is explicit, never found by comparison.
    let p = ok(patch("[x (Signal F32)]", "(outputs :v (+ (abs x) (abs x)))"));
    assert_eq!(p.bindings.len(), 4);
}

#[test]
fn only_the_demanded_part_is_evaluated() {
    let p = ok(patch(
        "[x (Signal F32)] [y (Signal F32)]",
        "(let [s (abs x) e (lag s :key \"e\" :attack (seconds 0.1) :release (seconds 0.1)) f (lag y :key \"f\" :attack (seconds 0.1) :release (seconds 0.1))] (outputs :a (+ e 1.0) :b (* f 2.0) :c s))",
    ));
    let mut s = ok(Sim::new(&p, target()));
    let f = ok(s.step(&inputs(&[("x", 1.0), ("y", 1.0)]), Some(&["a"]), DT));
    let keys: Vec<&str> = f.values.keys().map(String::as_str).collect();
    assert_eq!(keys, ["main/a/add", "main/e", "main/s/abs", "main/x"]);
    assert_eq!(f.outputs.len(), 1);
    assert_eq!(s.export().keys().collect::<Vec<_>>(), ["main/e"], "a cell outside the demand is not advanced");
    // A missing input is reported only where it is demanded.
    let f = ok(s.step(&inputs(&[("x", 1.0)]), Some(&["c"]), DT));
    assert!(f.unsupported.is_empty());
    let f = ok(s.step(&inputs(&[("x", 1.0)]), None, DT));
    assert_eq!(f.unsupported.len(), 1);
    assert!(f.unsupported[0].starts_with("b:"));
    // A changed input changes exactly its dependents.
    let step = |x: f32, y: f32| ok(ok(Sim::new(&p, target())).step(&inputs(&[("x", x), ("y", y)]), None, DT)).values;
    let (base, dirty) = (step(1.0, 1.0), step(1.0, 2.0));
    let changed: BTreeSet<&str> = base.iter().filter(|(k, v)| dirty[*k] != **v).map(|(k, _)| k.as_str()).collect();
    assert_eq!(changed, BTreeSet::from(["main/b/mul", "main/f", "main/y"]));
}

// ---------------------------------------------------------------- the reference follower

const ENVELOPE: &str =
    "(defn envelope [[a (Signal F32)] [k Str]] (Signal F32) (lag a :key k :attack (seconds 0.035) :release (seconds 0.32)))";

fn follower(attack: f64, release: f64) -> Program {
    ok(patch("[x (Signal F32)]", &format!("(outputs :y (lag x :key \"env\" :attack (seconds {attack:?}) :release (seconds {release:?})))")))
}

fn feed(s: &mut Sim, xs: &[f64]) -> Vec<f64> {
    xs.iter().map(|x| ok(s.step(&inputs(&[("x", *x as f32)]), None, DT)).output("y").unwrap().f32().unwrap() as f64).collect()
}

#[test]
fn f32_lag_pulse_restart_and_initial_value() {
    let fixture: Value = serde_json::from_str(&read("tests/fixtures/lag.json")).unwrap();
    let rows: Vec<(f64, f64)> =
        fixture["trace"].as_array().unwrap().iter().map(|r| (r[0].as_f64().unwrap(), r[1].as_f64().unwrap())).collect();
    let xs: Vec<f64> = rows.iter().map(|r| r.0).collect();
    let p = follower(fixture["attack"].as_f64().unwrap(), fixture["release"].as_f64().unwrap());
    let mut s = ok(Sim::new(&p, target()));
    let first = feed(&mut s, &xs);
    // The recurrence of the specification, in binary64, written out here a second time.
    let mut y = 0.0;
    for ((x, want), got) in rows.iter().zip(&first) {
        let tau = if *x > y { 0.035 } else { 0.32 };
        y = x + (y - x) * f64::exp(-(1.0 / 60.0) / tau);
        assert!((got - want).abs() <= 1e-6 && (y - want).abs() <= 1e-12, "{got} {y} {want}");
    }
    // Without a restart the follower continues, after a restart the first tick starts from zero again.
    assert!((feed(&mut s, &xs)[0] - rows[0].1).abs() > 0.1);
    s.reset();
    assert_eq!((s.tick, feed(&mut s, &xs)), (0, first));
    // A tick without elapsed time does not move the value.
    let held = s.export();
    ok(s.step(&inputs(&[("x", 1.0)]), None, 0.0));
    assert_eq!(s.export(), held);
    for dt in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(code(s.step(&inputs(&[("x", 1.0)]), None, dt)), "E461");
    }
}

#[test]
fn lag_with_zero_or_negative_time() {
    assert_eq!(feed(&mut ok(Sim::new(&follower(0.0, 0.0), target())), &[1.0, -2.0, 0.5]), [1.0, -2.0, 0.5]);
    let half = feed(&mut ok(Sim::new(&follower(0.0, 0.32), target())), &[1.0, 0.0]);
    assert!(half[0] == 1.0 && half[1] > 0.9);
    let lag = |a: &str| rejected("[x (Signal F32)]", &format!("(lag x :key \"k\" :attack {a} :release (seconds 0.1))"));
    assert_eq!((lag("(seconds -0.1)"), lag("(- (seconds 0.1) (seconds 0.2))")), ("E210".into(), "E210".into()));
    // A time that varies per tick is not part of this contract.
    assert_eq!(lag("x"), "E210");
}

#[test]
fn f31_sizes_for_a_full_envelope() {
    // The envelope is an input here, as the fixture demands: `e` equals one.
    let src = read("examples/cube.tdl").replace("(envelope audio)", "(clamp audio 0.0 1.0)");
    let f = run(&ok(compile(&src)), &[("audio", 1.0)]);
    let Some(Val::Shape(m)) = f.output("body") else { panic!("{f:?}") };
    for (k, want) in [("sizex", 1.55), ("sizey", 3.2), ("sizez", 1.55)] {
        assert!((m[k].f64().unwrap() - want).abs() <= 1e-6, "{k} {m:?}");
    }
}

// ---------------------------------------------------------------- identity

#[test]
fn f05_a_coefficient_change_is_one_field() {
    let src = read("examples/cube.tdl");
    let fixture: Value = serde_json::from_str(&read("tests/fixtures/acceptance.json")).unwrap();
    let want = &fixture.as_array().unwrap().iter().find(|f| f["id"] == "F05").unwrap()["expected"];
    let (old, new) = (graph(&src), graph(&src.replace("2.2", "2.4")));
    let mut w = World::new(&old);
    let handles: Vec<_> = w.live.objects.iter().map(|o| o.handle.clone()).collect();
    let plan = ok(w.sync(&new, &Default::default()));
    let ops = serde_json::to_value(&plan.operations).unwrap();
    assert_eq!(ops.as_array().unwrap().len(), 1);
    for k in ["id", "field", "mode", "before", "after"] {
        assert_eq!(ops[0][k], want[k], "{k}");
    }
    assert_eq!((ops[0]["kind"].as_str(), ops[0]["expected_type"].as_str()), (Some("SetParam"), Some("mathCHOP")));
    assert!(plan.state.is_empty() && plan.approvals_required.is_empty() && plan.removed.is_empty());
    assert_eq!(w.live.objects.iter().map(|o| o.handle.clone()).collect::<Vec<_>>(), handles);
    let states = |g: &tdl::graph::Graph| g.nodes.iter().filter_map(|n| n.state_id.clone()).collect::<Vec<_>>();
    assert_eq!(states(&old), states(&new));
    assert_eq!(states(&old), ["main/e/env"]);
}

fn state_ids(src: &str) -> BTreeSet<String> {
    ok(compile(src)).states.iter().map(|s| s.id.clone()).collect()
}

#[test]
fn f29_calls_are_identified_by_their_binder() {
    let f = |body: &str| state_ids(&format!("(module t) {ENVELOPE} (defpatch main [[a (Signal F32)] [b (Signal F32)]] {body})"));
    let want = BTreeSet::from(["main/leftEnv/env".to_string(), "main/rightEnv/env".into()]);
    assert_eq!(f("(let [leftEnv (envelope a \"env\") rightEnv (envelope b \"env\")] (outputs :l leftEnv :r rightEnv))"), want);
    assert_eq!(
        f("(let [other (abs a) rightEnv (envelope b \"env\") leftEnv (envelope a \"env\")] (outputs :r rightEnv :l leftEnv :o other))"),
        want
    );
    // Without a name for each call the two states cannot be told apart.
    let r = compile(&format!(
        "(module t) {ENVELOPE} (defpatch main [[a (Signal F32)]] (outputs :v (+ (envelope a \"env\") (envelope a \"env\"))))"
    ));
    let d = r.err().unwrap();
    assert_eq!((d.code.as_str(), d.secondary.is_empty()), ("E223", false));
}

#[test]
fn f40_equal_loop_keys_stay_apart_and_survive_reordering() {
    let f = |xs: &str, ys: &str| {
        state_ids(&format!(
            "(module t) {ENVELOPE} (defpatch main [[a (Signal F32)]] (let [left (for [i {xs} :key i] (envelope a \"env\")) right (for [i {ys} :key i] (envelope a \"env\"))] (outputs :l left :r right)))"
        ))
    };
    let ids = f("[1 2 3]", "[1 2 3]");
    assert_eq!(ids.len(), 6);
    assert!(ids.contains("main/left/i:2/env") && ids.contains("main/right/i:2/env"));
    assert_eq!(f("[3 1 2]", "[2 3 1]"), ids);
    // An inserted item does not move its neighbours. Int and Str keys never meet.
    assert!(f("[1 9 2 3]", "[1 2 3]").is_superset(&ids));
    assert!(f("[\"1\" \"2\"]", "[1 2 3]").contains("main/left/s:1/env"));
    let dup = compile(&format!(
        "(module t) {ENVELOPE} (defpatch main [[a (Signal F32)]] (outputs :l (for [i [1 1] :key i] (envelope a \"env\"))))"
    ));
    assert_eq!(code(dup), "E202");
    // Values follow the record key, not the position.
    let src = |order: &str| {
        format!(
            "(module t) (defpatch main [[a (Signal F32)]] (let [xs (for [r [{order}] :key (get r :serial)] (* a (get r :k)))] (outputs :v xs)))"
        )
    };
    let paths = |order: &str| ok(compile(&src(order))).bindings.iter().map(|b| b.path.clone()).collect::<BTreeSet<_>>();
    let (r1, r2) = ("{:serial \"A/1\" :k 1.0}", "{:serial \"B\" :k 2.0}");
    assert_eq!(paths(&format!("{r1} {r2}")), paths(&format!("{r2} {r1}")));
    assert!(paths(r1).iter().any(|p| p.contains("s:A%2F1")), "separators inside keys are escaped");
}

#[test]
fn layout_and_names_of_definitions_do_not_change_the_native_graph() {
    let a = "(module t)
(def half 0.5)
(defn scale [[x (Signal F32)] [k F32]] (Signal F32) (* x k))
(defn env [[x (Signal F32)]] (Signal F32) (lag x :key \"env\" :attack (seconds 0.1) :release (seconds 0.2)))
(define-syntax twice (syntax-rules () ((_ v) (let [t v] (+ t t)))))
(defpatch main [[audio (Signal F32)]]
  (let [e (env audio) w (scale e half) d (twice w)]
    (outputs :body (td/boxSOP :id \"body\" :sizex w :sizey d) :glow e)))";
    let want = graph(a).fingerprint();
    // Comments, line ends and spacing.
    let spaced = a.replace('\n', "  ; note )\r\n\r\n\t").replace("] (", "]\n(");
    assert_ne!(spaced, a);
    assert_eq!(graph(&spaced).fingerprint(), want);
    // Names of functions, constants, parameters and macro variables.
    let renamed = a
        .replace("half", "ratio")
        .replace("scale", "gain-of")
        .replace("(env audio)", "(follower audio)")
        .replace("defn env [[x", "defn follower [[x")
        .replace("[[x (Signal F32)]", "[[value (Signal F32)]")
        .replace("(* x k)", "(* value k)")
        .replace("(lag x ", "(lag value ")
        .replace("twice", "double")
        .replace("[t v] (+ t t)", "[t arg] (+ t t)")
        .replace("((_ v)", "((_ arg)");
    assert_eq!(graph(&renamed).fingerprint(), want, "{renamed}");
    // Independent definitions in reverse order.
    let mut forms: Vec<&str> = a.split("\n(").collect();
    let head = forms.remove(0);
    forms.reverse();
    let reordered = format!("{head}\n({}", forms.join("\n("));
    assert!(reordered.find("defpatch").unwrap() < reordered.find("def half").unwrap());
    assert_eq!(graph(&reordered).fingerprint(), want);
    // Two builds are identical, and a changed number is not.
    assert_eq!(serde_json::to_string(&graph(a)).unwrap(), serde_json::to_string(&graph(a)).unwrap());
    assert_ne!(graph(&a.replace("0.5", "0.6")).fingerprint(), want);
}

// ---------------------------------------------------------------- provenance

fn native(src: &str) -> tdl::compiler::Native {
    ok(native_with(src, Level::Native, &[], BTreeMap::new()))
}

fn text_of<'a>(src: &'a str, s: &tdl::diag::Span) -> &'a str {
    &src[s.start..s.end]
}

#[test]
fn origins_answer_both_directions() {
    let src = read("examples/cube.tdl");
    let n = native(&src);
    // Physical field to source literal, with the call and lowering steps.
    let o = n.origins.find("main/h/mul", Some("par.gain"))[0];
    assert_eq!(
        (text_of(&src, &o.spans[0]), o.inverse.as_deref(), &o.logical),
        ("2.2", Some("unique_literal"), &vec!["main/h/mul".to_string()])
    );
    let o = n.origins.find("main/e/env", None)[0];
    assert!(o.passes.contains(&"inline".to_string()));
    assert_eq!(text_of(&src, &o.calls[0]), "(envelope audio)");
    assert!(text_of(&src, &o.spans[0]).starts_with("(lag"));
    assert_eq!(n.origins.files.len(), 1);
    // Every node and every written field has an origin inside the file.
    for node in &n.graph.nodes {
        for field in std::iter::once(None).chain(node.params.keys().map(|k| Some(format!("par.{k}")))) {
            let o = n.origins.find(&node.id, field.as_deref());
            assert!(
                !o.is_empty() && o.iter().all(|o| o.spans.iter().all(|s| s.end <= src.len() && s.start < s.end)),
                "{} {field:?}",
                node.id
            );
        }
    }
}

#[test]
fn origins_are_many_to_many() {
    // One logical operation becomes two operators.
    let n = native("(module t) (defpatch main [[x (Signal F32)]] (outputs :v (- 1.0 x)))");
    let found: BTreeSet<&str> = n.origins.find("main/v/sub", None).iter().map(|o| o.physical.as_str()).collect();
    assert_eq!(found, BTreeSet::from(["main/v/sub", "main/v/sub/const0"]));
    // One operator carries two logical values: the operator and its selected channel.
    let n =
        native("(module t) (defpatch main [[c CHOP]] (let [k (td/nullCHOP :id \"k\" :inputs [c])] (outputs :v (* (channel k 0) 2.0))))");
    let logical: BTreeSet<&str> = n.origins.find("main/k", None).iter().flat_map(|o| &o.logical).map(String::as_str).collect();
    assert_eq!(logical, BTreeSet::from(["main/k", "main/v/channel"]));
    assert!(n.origins.eliminated.iter().any(|e| e.0 == "main/v/channel"));
    // A state cell carries its read and its initializer.
    let n = native(&format!("(module e)\n{}", read("examples/echo.fragment.tdl").replace("defpatch echo", "defpatch main")));
    let o = n.origins.find("main/echo", None)[0];
    assert_eq!(o.logical.len(), 2, "{o:?}");
}

#[test]
fn an_edit_has_no_inverse_unless_one_literal_explains_it() {
    let inverse = |n: &tdl::compiler::Native, id: &str, f: &str| {
        let o = n.origins.find(id, Some(f));
        assert_eq!(o.len(), 1, "{id} {f}");
        o[0].inverse.clone()
    };
    // The literal inside the function serves two operators.
    let n = native(
        "(module t) (defn f [[x (Signal F32)]] (Signal F32) (* x 3.0)) (defpatch main [[x (Signal F32)]] (let [a (f x) b (f x) c (* x 4.0)] (outputs :a a :b b :c c)))",
    );
    assert_eq!((inverse(&n, "main/a/mul", "par.gain"), inverse(&n, "main/b/mul", "par.gain")), (None, None));
    assert_eq!(inverse(&n, "main/c/mul", "par.gain").as_deref(), Some("unique_literal"));
    // A computed value, a negated literal and a macro template have no single editable literal.
    let n = native(
        "(module t) (define-syntax m (syntax-rules () ((_ x) (* x 5.0)))) (def k 2.0) (defpatch main [[x (Signal F32)]] (let [a (* x (+ 1.0 2.0)) b (- x 1.0) c (m x) d (* x k)] (outputs :a a :b b :c c :d d)))",
    );
    for (id, f) in [("main/a/mul", "par.gain"), ("main/b/sub", "par.postoff"), ("main/c/mul", "par.gain"), ("main/d/mul", "par.gain")] {
        assert_eq!(inverse(&n, id, f), None, "{id}");
    }
    assert_eq!(n.origins.find("main/c/mul", Some("par.gain"))[0].macros.len(), 1);
    assert_eq!(n.graph.node("main/b/sub").unwrap().params["postoff"].logical(), Some(json!({"mode": "constant", "value": -1.0})));
}
