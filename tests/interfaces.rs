//! Components as reusable parts: their controls are parameters that whoever uses them can set, drive, bind and read.
use crate::common::*;
use std::collections::BTreeMap;
use tdl::graph::{CONTROLS, Graph};
use tdl::lower::Level;

/// A function that makes a component, used in every test.
const VOICE: &str = r#"(module t)
(defn voice [[k F32]] component
  (component [gain (slider 1.0 0.0 2.0) tint (color 1.0 0.5 0.0) look (choice "add" ["add" "sub"] :labels ["Add" "Subtract"]) on (toggle true)]
    (td/constantCHOP :id "level" :const0value gain :const2value k :const1value (get tint :g))))"#;

fn build(body: &str) -> Graph {
    ok(native_with(&format!("{VOICE}\n(defpatch main [] {body})"), Level::References, &[], BTreeMap::new())).graph
}

fn refused(body: &str) -> tdl::diag::Diagnostic {
    let r = native_with(&format!("{VOICE}\n(defpatch main [] {body})"), Level::References, &[], BTreeMap::new());
    *r.err().unwrap_or_else(|| panic!("this was not refused: {body}"))
}

/// A parameter as the bridge gets it.
fn driver(g: &Graph, name: &str, param: &str) -> String {
    match named(g, name).params.get(param) {
        None => "-".into(),
        Some(d) => serde_json::to_string(d).unwrap(),
    }
}

#[test]
fn instances_of_a_component_have_values_of_their_own() {
    let g = build(
        r#"(let [lfo (td/lfoCHOP :id "lfo")
                 a (voice 1.0)
                 b (with (voice 2.0) :gain 0.25 :look "sub")
                 c (with (voice 3.0) :gain (channel lfo 0) :tint [0.1 0.2 0.3])]
             (outputs :a a :b b :c c))"#,
    );
    assert_eq!(driver(&g, "a", "Gain"), "-");
    assert_eq!(driver(&g, "b", "Gain"), r#"{"mode":"constant","value":0.25}"#);
    assert_eq!(driver(&g, "b", "Look"), r#"{"mode":"constant","value":"sub"}"#);
    assert!(driver(&g, "c", "Gain").contains("expression"), "{}", driver(&g, "c", "Gain"));
    assert!(driver(&g, "c", "Tintg").contains("0.2"), "{}", driver(&g, "c", "Tintg"));
    // The definition is the same everywhere.
    assert_eq!(driver(&g, "a", CONTROLS), driver(&g, "b", CONTROLS));
}

#[test]
fn a_component_sets_its_own_controls_among_its_options() {
    let g = ok(native_with(
        r#"(module t) (defpatch main []
             (let [lfo (td/lfoCHOP :id "lfo")
                   box (component :pars {:gain (channel lfo 0)} [gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain))]
               (outputs :box box)))"#,
        Level::References,
        &[],
        BTreeMap::new(),
    ))
    .graph;
    assert!(driver(&g, "box", "Gain").contains("expression"));
}

#[test]
fn controls_are_read_and_bound_from_outside_without_warnings() {
    let text = format!(
        r#"{VOICE}
(defpatch main []
  (let [a (voice 1.0)
        b (with (voice 2.0) :gain (bind (param (ref a) :Gain)))
        out (td/constantCHOP :id "out" :const0value (td-expr F32 :reads {{:a (ref a)}} :body (* 2.0 (param :a :Gain))))]
    (outputs :a a :b b :out out)))"#
    );
    let n = ok(native_with(&text, Level::References, &[], BTreeMap::new()));
    assert!(n.logical.warnings.iter().all(|w| w.code != "W312"), "{:?}", n.logical.warnings);
    assert!(driver(&n.graph, "b", "Gain").contains("bind"), "{}", driver(&n.graph, "b", "Gain"));
    assert!(driver(&n.graph, "out", "const0value").contains("Gain"));
}

#[test]
fn mistakes_with_controls_from_outside_are_explained() {
    let one = |x: &str| refused(&format!("(let [a (with (voice 1.0) {x})] (outputs :a a))"));
    let d = one(":gian 1.0");
    assert_eq!(d.code, "E302");
    assert!(format!("{d:?}").contains("Gain"), "{d:?}");
    for (x, code) in
        [(":gain 3.0", "E313"), (":gain \"loud\"", "E210"), (":look \"mul\"", "E313"), (":tint [1.0 2.0]", "E210"), (":id \"x\"", "E211")]
    {
        assert_eq!(one(x).code, code, "{x}");
    }
    assert_eq!(refused("(let [a (voice 1.0) b (with a :gain 0.5)] (outputs :b b))").code, "E211");
    assert_eq!(refused("(let [a (with (td/constantCHOP :id \"c\") :const0value 0.5)] (outputs :a a))").code, "E210");
}

#[test]
fn a_nested_component_is_configured_by_its_parent() {
    let g = build(
        r#"(let [deck (component [master (slider 0.5 0.0 1.0)]
                        (let [left (with (voice 1.0) :gain master)] left))]
             (outputs :deck deck))"#,
    );
    let d = driver(&g, "deck/left", "Gain");
    assert!(d.contains("Master"), "{d}");
}

/// The advice of E210 names two ways, and both have to work.
#[test]
fn a_control_for_a_function_is_answered_with_what_works() {
    let text = |define: &str, with: &str| {
        format!(
            "(module t) {define} (defpatch main [] (let [a (component [size (slider 1.0 0.0 2.0) deep (toggle true)] {with})] (outputs :a a)))"
        )
    };
    let compiled = |t: &str| native_with(t, Level::References, &[], BTreeMap::new());
    let plain = "(defn ball [[r F32]] CHOP (td/constantCHOP :id \"k\" :const0value r))";
    for (define, call) in [
        (plain, "(ball size)"),
        (&*plain.replace("[r F32]", "[r (Signal F32)]"), "(ball size)"),
        (&*plain.replace("[r F32]", "[r Bool]").replace(" :const0value r", ""), "(ball deep)"),
        (plain, "(ball (td-expr F32 :body (* 2.0 size)))"),
    ] {
        let d = compiled(&text(define, call)).err().unwrap_or_else(|| panic!("{define} takes {call}"));
        assert!(d.code == "E210" && d.message.contains("(Driver"), "{d}");
        assert!(d.fixes[0].message.contains("define-syntax") && d.fixes[0].message.contains("(with (name) :control x)"), "{d:?}");
    }
    let as_macro = "(define-syntax ball (syntax-rules () ((_ x) (td/constantCHOP :id \"k\" :const0value x))))";
    let as_component = "(defn ball [] component (component [r (slider 1.0 0.0 2.0)] (td/constantCHOP :id \"k\" :const0value r)))";
    ok(compiled(&text(as_macro, "(ball size)")));
    let g = ok(compiled(&text(as_component, "(let [b (with (ball) :r size)] b)"))).graph;
    assert!(driver(&g, "a/b", "R").contains("Size"), "{}", driver(&g, "a/b", "R"));
    // Something else that does not fit gets no such advice.
    let d = compiled(&text(plain, "(ball \"1\")")).err().unwrap();
    assert!(d.fixes.iter().all(|f| !f.message.contains("define-syntax")), "{d:?}");
}

#[test]
fn a_clone_has_the_controls_of_its_master_with_its_own_values() {
    let g = build(r#"(let [a (voice 1.0) b (td/baseCOMP :id "b" :clone (ref a) :gain 1.5)] (outputs :a a :b b))"#);
    assert_eq!(driver(&g, "b", CONTROLS), driver(&g, "a", CONTROLS));
    assert_eq!(driver(&g, "b", "Gain"), r#"{"mode":"constant","value":1.5}"#);
}

#[test]
fn a_clone_with_contents_of_its_own_is_a_warning() {
    let told = |more: &str| {
        let part = format!(r#"(component :id "b" :class baseCOMP {more} (td/constantCHOP :id "k"))"#);
        let text = format!(
            "(module t) (defpatch main [] (let [a (component :id \"a\" {{:k (td/constantCHOP :id \"k\")}}) b {part}] (outputs :b b)))"
        );
        let n = ok(native_with(&text, Level::References, &[], BTreeMap::new()));
        n.logical.warnings.into_iter().filter(|w| w.code == "W320").map(|w| w.message).collect::<Vec<_>>()
    };
    assert_eq!(
        told(":clone (ref a)"),
        ["`main/b` is a clone, so TouchDesigner replaces what the program makes in it by copies from its master"]
    );
    assert_eq!(told(":clone (direct a)"), told(":clone (ref a)"));
    assert!(told(":clone (ref a) :enablecloning false").is_empty());
    assert!(told("").is_empty());
}

#[test]
fn what_the_bridge_would_not_take_is_said_at_the_control() {
    let told = |controls: &str| {
        let text = format!("(module t) (defpatch main [] (let [c (component [{controls}] (td/constantCHOP :id \"k\"))] (outputs :c c)))");
        native_with(&text, Level::References, &[], BTreeMap::new()).err().map(|d| (d.code.to_string(), d.message.clone()))
    };
    let error = |m: &str| Some(("E211".to_string(), m.to_string()));
    let s = "(slider 1.0 0.0 2.0)";
    assert_eq!(told(&format!("q (sequence 2 [a-b {s} ab {s}])")), error("two controls of a block would share the parameter name `ab`"));
    assert_eq!(told(&format!("{} {s}", "a".repeat(82))), error("the name of a control has at most 81 letters and digits"));
    assert_eq!(told(&format!("a (text \"{}\")", "x".repeat(1000))), error("a text of a control has at most 999 letters"));
    // The name of a header is no word of the program, so a long text only gets a shorter one.
    assert_eq!(told(&format!(":header \"{}\" a {s}", "x".repeat(200))), None);
}

#[test]
fn sequences_and_python_parameters_are_controls() {
    let text = r#"(module t) (defpatch main []
      (let [p (with (component [points (sequence 2 [pos (xy 0.0 0.0) weight (slider 1.0 0.0 2.0)]) hook (python)]
                      (td/constantCHOP :id "c" :const0value (get (get (at points 1) :pos) :y) :const1value (get (at points 0) :weight)))
                    :points [{:weight 0.5} {:pos [3.0 4.0]} {:weight 1.5}])]
        (outputs :p p)))"#;
    let g = ok(native_with(text, Level::References, &[], BTreeMap::new())).graph;
    assert!(driver(&g, "p/c", "const0value").contains("Points1posy"), "{}", driver(&g, "p/c", "const0value"));
    assert!(driver(&g, "p", "Points0weight").contains("0.5"));
    assert!(driver(&g, "p", "Points1posy").contains("4.0"));
    assert!(driver(&g, "p", "Points2weight").contains("1.5"));
    assert!(driver(&g, "p", CONTROLS).contains("python"));
}

#[test]
fn a_changed_interface_comes_back_from_the_network() {
    let g = build(r#"(let [a (with (voice 1.0) :gain 0.25) b (voice 2.0)] (outputs :a a :b b))"#);
    let mut w = World::new(&g);
    ok(w.sync(&g, &Default::default()));
    // A person moves a control that the program sets: an edit like any other, which stays.
    let id = named(&g, "a").id.clone();
    w.edit(&id, "Gain", 0.75);
    ok(w.sync(&g, &Default::default()));
    assert_eq!(w.value(&id, "Gain"), 0.75);
}

#[test]
fn the_interface_goes_through_functions_and_choices() {
    // What both have can be set, whichever it is.
    let g = build(
        r#"(let [a (with (if true (voice 1.0) (component [gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "other" :const0value gain))) :gain 0.5)]
             (outputs :a a))"#,
    );
    assert!(driver(&g, "a", "Gain").contains("0.5"));
    let text = format!(
        "{VOICE}\n(defn loud [[g F32]] component (with (voice 1.0) :gain g))\n(defpatch main [] (let [a (loud 1.5) b (with (loud 1.0) :gain 0.5)] (outputs :a a :b b)))"
    );
    let g = ok(native_with(&text, Level::References, &[], BTreeMap::new())).graph;
    assert!(driver(&g, "a", "Gain").contains("1.5"));
    assert!(driver(&g, "b", "Gain").contains("0.5"));
}

#[test]
fn a_function_that_gives_no_component_or_itself_is_refused() {
    let one = |f: &str| {
        code(native_with(
            &format!("(module t)\n{f}\n(defpatch main [] (let [a (f)] (outputs :a a)))"),
            Level::References,
            &[],
            BTreeMap::new(),
        ))
    };
    assert_eq!(one("(defn f [] component (td/constantCHOP :id \"c\"))"), "E210");
    assert_eq!(one("(defn f [] component (f))"), "E222");
    assert_eq!(one("(defn f [] component (g)) (defn g [] component (f))"), "E222");
}

#[test]
fn a_control_never_has_the_name_of_a_parameter_in_a_block() {
    for list in ["p (sequence 1 [x (slider 0.0 0.0 1.0)]) p2x (toggle true)", "p2x (toggle true) p (sequence 1 [x (slider 0.0 0.0 1.0)])"] {
        let text = format!("(module t) (defpatch main [] (let [a (component [{list}] (td/constantCHOP :id \"c\"))] (outputs :a a)))");
        assert_eq!(code(native_with(&text, Level::References, &[], BTreeMap::new())), "E202", "{list}");
    }
}

#[test]
fn the_mixer_uses_one_component_several_times() {
    let n = ok(native_with(&read("examples/mixer/src/main.tdl"), Level::References, &[], BTreeMap::new()));
    assert!(n.logical.warnings.is_empty(), "{:?}", n.logical.warnings);
    let g = n.graph;
    assert!(driver(&g, "desk/bass", "Gain").contains("Master"));
    assert!(driver(&g, "desk/sparkle", "Gain").contains("bind"));
    assert!(driver(&g, "desk/sparkle", "Bands2level").contains("0.5"));
    let (a, b) = (driver(&g, "desk/bass", CONTROLS), driver(&g, "desk/voice", CONTROLS));
    assert!(a == b && a.len() > 10);
}

#[test]
fn code_in_a_python_parameter_needs_the_policy_for_it() {
    let one = |start: &str, set: &str, level: Level| {
        let text = format!(
            "(module t) (defpatch main [] (let [a (with (component [hook (python {start})] (td/constantCHOP :id \"c\")) {set})] (outputs :a a)))"
        );
        native_with(&text, level, &[], BTreeMap::new()).map(|n| n.graph).map_err(|d| d.code)
    };
    for (start, set) in [("\"op('x')\"", ""), ("", ":hook \"op('x')\"")] {
        assert_eq!(one(start, set, Level::Declared).err().as_deref(), Some("E610"), "{start}{set}");
        assert!(one(start, set, Level::Open).is_ok(), "{start}{set}: {:?}", one(start, set, Level::Open).err());
    }
    assert!(one("", "", Level::References).is_ok());
}

#[test]
fn the_example_in_the_guide_compiles_and_the_outer_with_wins() {
    let guide = read("docs/USAGE.md");
    let block = guide.split("```lisp\n").find(|b| b.starts_with("(defn voice")).unwrap().split("```").next().unwrap();
    let n = ok(native_with(&format!("(module t)\n{block}"), Level::References, &[], BTreeMap::new()));
    assert!(n.logical.warnings.is_empty(), "{:?}", n.logical.warnings);
    assert!(driver(&n.graph, "e", "Points2weight").contains("2.0"));
    let g = build("(let [a (with (with (voice 1.0) :gain 0.25 :look \"sub\") :gain 0.75 :flags {:viewer true})] (outputs :a a))");
    assert!(driver(&g, "a", "Gain").contains("0.75") && driver(&g, "a", "Look").contains("sub"));
    assert!(driver(&g, "a", "@flag.viewer").contains("true"));
}
