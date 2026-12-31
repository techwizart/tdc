//! Components: a part of the program that stands in a network of its own.
use crate::common::*;
use std::collections::BTreeMap;
use tdl::graph::{Driver, Graph, container, relative, resolve};
use tdl::lower::Level;
use tdl::sync::Decisions;

const WALK: &str = r#"(module t)
(define-syntax follower
  (syntax-rules ()
    ((_ source k)
     (component
       (let [own (td/constantCHOP :id "own" :const0value (td-expr F32 :reads {:s (ref source)} :body (* k (channel :s 0))))
             sum (td/mathCHOP :id "sum" :inputs [own source] :chopop "add")]
         {:own own :sum sum})))))
(defpatch main []
  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        a (follower clock 2.0)
        b (follower (get a :sum) 3.0)
        out (td/mathCHOP :id "out" :inputs [(get a :sum) (get b :sum) clock] :chopop "add")]
    (outputs :v out)))"#;

fn build(text: &str) -> Graph {
    ok(native_with(text, Level::References, &[], BTreeMap::new())).graph
}

#[test]
fn a_component_holds_its_operators_and_wires_stay_inside() {
    let g = build(WALK);
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
    for n in ["clock", "a", "a/own", "a/sum", "b", "b/own", "b/sum", "out"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    assert_eq!(named(&g, "a").class, "baseCOMP");
    assert_eq!(named(&g, "a/own").id, "main/a/@/own");
    for n in &g.nodes {
        assert!(n.inputs.iter().flatten().all(|w| container(&w.src) == container(&n.id)), "{}", n.name);
    }
    // One connector per source, and code names operators from where it stands.
    assert_eq!(named(&g, "a/in_clock").class, "inCHOP");
    assert_eq!(named(&g, "a/out_sum").class, "outCHOP");
    let from = |n: &str| named(&g, n).inputs.iter().flatten().map(|w| (w.src.as_str(), w.out)).collect::<Vec<_>>();
    assert_eq!(from("a"), [("main/clock", 0)]);
    assert_eq!(from("b"), [("main/a/@", 0)]);
    assert_eq!(from("out"), [("main/a/@", 0), ("main/b/@", 0), ("main/clock", 0)]);
    let Driver::Expression { expr, reads, .. } = &named(&g, "b/own").params["const0value"] else { panic!("no expression") };
    assert!(expr.contains("op('in_a_sum')") && reads == &["main/b/@/in/a/sum"], "{expr} {reads:?}");
    // Without the borders every reader has its real source again.
    let d = g.direct(target());
    assert!(d.nodes.iter().all(|n| !n.name.contains("in_") && !n.name.contains("out_")));
    let out = d.nodes.iter().find(|n| n.name == "out").unwrap();
    assert_eq!(out.inputs.iter().flatten().map(|w| w.src.as_str()).collect::<Vec<_>>(), ["main/a/@/sum", "main/b/@/sum", "main/clock"]);
}

#[test]
fn wires_pass_every_border_on_their_way() {
    let g = build(
        r#"(module t)
(defpatch main []
  (let [s (td/constantCHOP :id "s")
        a (component (let [b (component (let [x (td/nullCHOP :id "x" :inputs [s])] x)) y (td/nullCHOP :id "y" :inputs [b])] {:x b :y y}))
        c (component (let [d (component (td/mathCHOP :id "z" :inputs [(get a :x) (get a :y) s]))] d))
        r (td/feedbackTOP :id "r" :inputs [(external "img" TOP)] :top (ref (external "img" TOP)))]
    (outputs :v c :r r)))"#,
    );
    let from = |n: &str| named(&g, n).inputs.iter().flatten().map(|w| format!("{}:{}", w.src, w.out)).collect::<Vec<_>>();
    assert_eq!(from("a/b"), ["main/a/@/in/s:0"]);
    assert_eq!(from("c"), ["main/a/@:0", "main/a/@:1", "main/s:0"]);
    assert_eq!(named(&g, "c/d").inputs.len(), 3);
    assert_eq!(g.direct(target()).nodes.iter().find(|n| n.name == "c/d/z").unwrap().inputs[0].as_ref().unwrap().src, "main/a/@/b/@/x");
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn programs_without_components_do_not_change() {
    let flat = WALK.replace("(component\n", "(clone \"x\"\n");
    let g = build(&flat);
    assert!(g.nodes.iter().all(|n| !n.name.contains('/') && !n.name.contains("in_clock") && n.class != "baseCOMP"));
}

#[test]
fn names_are_relative_to_the_component() {
    for (from, to, text) in [
        ("a", "b", "b"),
        ("a", "c/b", "c/b"),
        ("c/a", "b", "../b"),
        ("c/a", "c/b", "b"),
        ("c/a", "c", "../c"),
        ("c/d/a", "c/e/b", "../e/b"),
        ("c/a", "/project1/x", "/project1/x"),
    ] {
        assert_eq!(relative(from, to), text);
        assert_eq!(resolve(from, text), to);
    }
    assert_eq!(resolve("c/a", "../../x"), "../../x");
}

#[test]
fn a_component_is_made_first_and_removed_last() {
    let g = build(WALK);
    let mut w = World::new(&g);
    assert_eq!(w.live.objects.len(), g.nodes.len());
    let again = ok(w.sync(&g, &Decisions::new()));
    assert!(again.operations.is_empty(), "{:?}", again.operations);
    let small = build(&WALK.replace("b (follower (get a :sum) 3.0)\n", "").replace("(get b :sum) ", ""));
    let p = ok(w.sync(&small, &Decisions::new()));
    let gone: Vec<&str> = p
        .operations
        .iter()
        .filter_map(|o| if let tdl::plan::Operation::DeleteNode { name, .. } = o { Some(name.as_str()) } else { None })
        .collect();
    let last = |n: &str| gone.iter().position(|x| *x == n).unwrap();
    assert!(last("b/own") < last("b") && last("b/sum") < last("b"), "{gone:?}");
    let p = ok(w.sync(&g, &Decisions::new()));
    let made: Vec<&str> = p
        .operations
        .iter()
        .filter_map(|o| if let tdl::plan::Operation::CreateNode { name, .. } = o { Some(name.as_str()) } else { None })
        .collect();
    let at = |n: &str| made.iter().position(|x| *x == n).unwrap();
    assert!(at("b") < at("b/own") && at("b") < at("b/sum"), "{made:?}");
}

#[test]
fn a_component_with_work_of_a_person_is_not_removed() {
    let g = build(WALK);
    let mut w = World::new(&g);
    w.live.objects.push(tdl::snapshot::Object {
        name: "b/mine".into(),
        class: "nullCHOP".into(),
        handle: Some("u1".into()),
        ..Default::default()
    });
    let small = build(&WALK.replace("b (follower (get a :sum) 3.0)\n", "").replace("(get b :sum) ", ""));
    assert_eq!(code(w.sync(&small, &Decisions::new())), "E731");
}

#[test]
fn equal_computations_in_two_components_stay_apart() {
    let text = "(module t)\n(defpatch main [[x (Signal F32)]]\n (let [a (component (let [v (* x 2.0) w (+ v x)] w)) b (component (let [v (* x 2.0) w (+ v x)] w))]\n (outputs :a a :b b)))";
    let n = ok(native_with(text, Level::References, &[], BTreeMap::new()));
    for c in ["a", "b"] {
        assert!(n.graph.nodes.iter().any(|x| x.name.starts_with(&format!("{c}/"))), "{c}");
    }
}

#[test]
fn a_component_needs_a_name() {
    let r = native_with("(module t)\n(defpatch main []\n (component (outputs :v 0.0)))", Level::References, &[], BTreeMap::new());
    assert!(["E103", "E210"].contains(&code(r).as_str()));
}

const PANEL: &str = r#"(module t)
(defpatch main []
  (let [s (td/constantCHOP :id "s")
        box (component [speed (slider 0.5 0.0 2.0) max-size (slider 3 1 8) glow (toggle true) look (choice "add" ["add" "sub"]) tint (color 1.0 0.4 0.2)]
              (let [a (td/constantCHOP :id "a" :const0value speed)
                    b (td/constantCHOP :id "b" :const0value (td-expr F32 :body (* 2.0 (+ speed (get tint :g)))))
                    inner (component (td/mathCHOP :id "m" :inputs [a s] :chopop look :gain (td-expr F32 :reads {:a (ref a)} :body (* speed (channel :a 0)))))]
                {:inner inner :b b}))]
    (outputs :v (get box :inner) :b (get box :b))))"#;

#[test]
fn controls_belong_to_their_component_and_are_read_by_name() {
    let g = build(PANEL);
    let Driver::Constant { value } = &named(&g, "box").params[tdl::graph::CONTROLS] else { panic!("no controls") };
    let list: serde_json::Value = serde_json::from_str(value.as_str().unwrap()).unwrap();
    assert_eq!(
        list,
        serde_json::json!([
            {"name": "Speed", "label": "Speed", "kind": "float", "default": 0.5, "min": 0.0, "max": 2.0},
            {"name": "Maxsize", "label": "Max size", "kind": "int", "default": 3, "min": 1, "max": 8},
            {"name": "Glow", "label": "Glow", "kind": "toggle", "default": true},
            {"name": "Look", "label": "Look", "kind": "choice", "default": "add", "choices": ["add", "sub"]},
            {"name": "Tint", "label": "Tint", "kind": "color", "default": [1.0, 0.4, 0.2]}
        ])
    );
    let expr = |n: &str, p: &str| match &named(&g, n).params[p] {
        Driver::Expression { expr, .. } => expr.clone(),
        d => panic!("{d:?}"),
    };
    assert_eq!(expr("box/a", "const0value"), "parent().par.Speed");
    assert_eq!(expr("box/b", "const0value"), "(2.0 * (parent().par.Speed + parent().par.Tintg))");
    assert_eq!(expr("box/inner/m", "chopop"), "parent(2).par.Look");
    assert_eq!(expr("box/inner/m", "gain"), "(parent(2).par.Speed * op('in_box_a')[0])");
    assert_eq!(g.nodes.iter().filter(|n| n.name == "box").count(), 1);
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn controls_that_cannot_work_are_refused() {
    let code = |controls: &str| {
        let t = format!("(module t) (defpatch main [] (let [b (component [{controls}] (td/constantCHOP :id \"a\"))] (outputs :v b)))");
        native_with(&t, Level::References, &[], BTreeMap::new()).err().map(|d| d.code.to_string())
    };
    assert_eq!(code("a (slider 0.5 0.0 1.0)"), None);
    for (bad, want) in [
        ("a (slider 3.0 0.0 1.0)", "E211"),
        ("a (slider 0.0 1.0 1.0)", "E211"),
        ("a (knob 1.0)", "E211"),
        ("a 1.0", "E211"),
        ("a (choice \"x\" [\"y\"])", "E211"),
        ("a (toggle 1)", "E210"),
        ("a-b (toggle true) ab (toggle true)", "E202"),
        ("tint (color 1.0 1.0 1.0) tintr (toggle true)", "E202"),
        ("a? (toggle true)", "E202"),
        ("a (button 1.0)", "E211"),
        ("a (xyz 1.0 2.0)", "E211"),
        ("a (xyz 1.0 2.0 3.0 :min 2.0 :max 1.0)", "E211"),
        ("a (pick NOP)", "E211"),
        ("a (slider 0.5 0.0 1.0 :color 1)", "E211"),
        ("a (slider 0.5 0.0 1.0 :enable b) b (toggle true)", "E211"),
        (":page \"\" a (toggle true)", "E211"),
        (":page 1 a (toggle true)", "E211"),
        (":tab \"x\" a (toggle true)", "E211"),
        (":header \"x\" :header \"x\"", "E202"),
    ] {
        assert_eq!(code(bad).as_deref(), Some(want), "{bad}");
    }
}

#[test]
fn a_macro_can_make_components_with_controls() {
    let g = build(
        r#"(module t)
(define-syntax ring (syntax-rules () ((_ start) (component [size (slider start 0.0 1.0)] (td/constantCHOP :id "c" :const0value size)))))
(defpatch main [] (let [a (ring 0.2) b (ring 0.7)] (outputs :a a :b b)))"#,
    );
    let text = |n: &str| serde_json::to_string(&named(&g, n).params[tdl::graph::CONTROLS]).unwrap();
    assert!(text("a").contains("0.2") && text("b").contains("0.7"));
}

#[test]
fn the_project_component_can_have_controls() {
    let body = |v: &str| {
        format!(
            "(let [a (td/constantCHOP :id \"a\" :const0value {v}) b (component (td/constantCHOP :id \"c\" :const0value {v}))] (outputs :a a :b b))"
        )
    };
    let plain = build(&format!("(module t) (defpatch main [] {})", body("0.5")));
    let g = build(&format!("(module t) (defpatch main [] (component [speed (slider 0.5 0.0 2.0)] {}))", body("speed")));
    let ids = |g: &Graph| g.nodes.iter().map(|n| n.id.clone()).filter(|i| i != "main/@").collect::<Vec<_>>();
    assert_eq!(ids(&g), ids(&plain));
    assert_eq!(named(&g, ".").id, "main/@");
    let expr = |n: &str| serde_json::to_string(&named(&g, n).params["const0value"]).unwrap();
    assert!(expr("a").contains("\"parent().par.Speed\"") && expr("b/c").contains("\"parent(2).par.Speed\""));
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

/// A panel that holds a scene: a camera, geometry with a control of its own, and the picture of both.
const SCENE: &str = r#"(module t)
(defpatch main []
  (let [spin (td/constantCHOP :id "spin")
        skin (td/constantMAT :id "skin")
        stage (component :class containerCOMP :w 640 :pars {:h 360}
                (let [cam (td/cameraCOMP :id "cam" :tz 5.0)
                      ball (component :class geometryCOMP :as self :material (ref skin) :ry (channel spin 0) :scale lift
                             :tx (td-expr F32 :reads {:g (ref self)} :body (* 2.0 (param :g :tz)))
                             [lift (slider 1.0 0.0 2.0)]
                             (td/sphereSOP :id "shape" :radx (param-of self)))
                      view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
                  {:view view :ball ball}))
        look (td/nullTOP :id "look" :inputs [(get stage :view)])]
    (outputs :image look)))
(define-syntax param-of (syntax-rules () ((_ x) (td-expr F32 :reads {:x x} :body (param :x :sx)))))"#;

fn driver(g: &Graph, name: &str, param: &str) -> String {
    match &named(g, name).params[param] {
        Driver::Expression { expr, .. } => expr.clone(),
        Driver::Reference { target } => target.clone(),
        Driver::Constant { value } => value.to_string(),
        d => panic!("{d:?}"),
    }
}

fn refused(body: &str) -> tdl::diag::Diagnostic {
    let t = format!("(module t)\n(defpatch main []\n {body})");
    *native_with(&t, Level::References, &[], BTreeMap::new()).err().unwrap_or_else(|| panic!("accepted: {body}"))
}

#[test]
fn a_component_has_a_class_and_parameters_of_its_own() {
    let g = build(SCENE);
    let class = |n: &str| named(&g, n).class.clone();
    assert_eq!([class("stage"), class("stage/ball"), class("stage/ball/shape")], ["containerCOMP", "geometryCOMP", "sphereSOP"]);
    assert_eq!((driver(&g, "stage", "w"), driver(&g, "stage", "h")), ("640".into(), "360".into()));
    // The identity comes from the name, not from what the body gives.
    assert_eq!(named(&g, "stage/ball").id, "main/stage/@/ball/@");
    // Its own controls and parameters are read at the component itself, a signal and a material come from outside.
    assert_eq!(driver(&g, "stage/ball", "scale"), "me.par.Lift");
    assert_eq!(driver(&g, "stage/ball", "tx"), "(2.0 * me.par.tz)");
    assert_eq!(driver(&g, "stage/ball", "ry"), "op('in_spin')[0]");
    assert_eq!(driver(&g, "stage/ball", "material"), "main/stage/@/in/skin");
    assert_eq!(driver(&g, "stage/ball/shape", "radx"), "parent().par.sx");
    // Geometry that is only rendered needs no connector.
    assert!(!g.nodes.iter().any(|n| n.name.starts_with("stage/ball/out") || n.name.starts_with("stage/ball/in")));
    assert_eq!(driver(&g, "stage/view", "geometry"), "main/stage/@/ball/@");
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn a_reference_to_a_component_means_what_fits() {
    let scene = |use_: &str| {
        let body = format!(
            "(let [geo (component :class geometryCOMP (td/sphereSOP :id \"s\")) both (component :class geometryCOMP {{:s (td/sphereSOP :id \"s\")}}) x {use_}] (outputs :x x :g geo))"
        );
        native_with(&format!("(module t)\n(defpatch main []\n {body})"), Level::References, &[], BTreeMap::new()).map(|n| n.graph)
    };
    // The contract of the parameter decides: a scene takes the object, a SOP parameter the operator in it.
    assert_eq!(driver(&ok(scene("(td/renderTOP :id \"x\" :geometry (ref geo))")), "x", "geometry"), "main/geo/@");
    assert_eq!(driver(&ok(scene("(td/soptoCHOP :id \"x\" :sop (ref geo))")), "x", "sop"), "main/geo/@/s");
    // The parameter that is read decides as well.
    let read = |p: &str| {
        ok(scene(&format!("(td/constantCHOP :id \"x\" :const0value (td-expr F32 :reads {{:g (ref geo)}} :body (param :g :{p})))")))
    };
    assert_eq!(driver(&read("sx"), "x", "const0value"), "op('geo').par.sx");
    assert_eq!(driver(&read("radx"), "x", "const0value"), "op('geo/s').par.radx");
    // Both fit: nothing is guessed. A record leaves only one meaning.
    let d = scene("(td/opviewerCOMP :id \"x\" :opviewer (ref geo))").unwrap_err();
    assert!(d.code == "E210" && d.message.contains("both fit here") && d.fixes[0].message.contains(":out x"), "{d:?}");
    assert_eq!(driver(&ok(scene("(td/opviewerCOMP :id \"x\" :opviewer (ref both))")), "x", "opviewer"), "main/both/@");
    assert_eq!(driver(&ok(scene("(td/opviewerCOMP :id \"x\" :opviewer (ref (get both :s)))")), "x", "opviewer"), "main/both/@/s");
    // The name can travel through `let`, records and lists.
    assert_eq!(
        driver(&ok(scene("(let [r (ref geo) c {:g r}] (td/renderTOP :id \"x\" :geometry (get c :g)))")), "x", "geometry"),
        "main/geo/@"
    );
    assert_eq!(driver(&ok(scene("(td/renderTOP :id \"x\" :geometry (ref (at [geo geo] 1)))")), "x", "geometry"), "main/geo/@");
}

#[test]
fn every_component_is_told_apart_from_its_operator_whatever_its_options() {
    let text = |r: &str| {
        format!(
            "(module t)\n(defpatch main []\n (let [a (component (td/cameraCOMP :id \"c\")) b (component {{:c (td/cameraCOMP :id \"c\")}}) x {r}] (outputs :x x)))"
        )
    };
    // On a wire it still stands for its value, and an operator that nobody refers to is still one that the compiler made.
    assert!(build(&text("(td/nullCOMP :id \"x\")")).generated.contains("main/a/@"));
    // Both fit. How the component is written, plain, with controls, a class, a name or flags, says nothing about what is meant.
    for options in ["", "[gain (slider 1.0 0.0 2.0)]", ":class baseCOMP", ":id \"deck\"", ":flags {:viewer false}"] {
        for (class, param) in [("replicatorCOMP", "master"), ("infoCHOP", "op"), ("windowCOMP", "winop"), ("opviewerCOMP", "opviewer")] {
            let d = refused(&format!(
                "(let [card (component {options} (td/textTOP :id \"t\")) x (td/{class} :id \"x\" :{param} (ref card))] (outputs :x x))"
            ));
            assert!(d.code == "E210" && d.message.contains("`(ref card)` may mean the component"), "{options} {class}: {d:?}");
            assert!(d.fixes[0].message.contains("{:out x}") && d.fixes[0].message.contains("(get card :out)"), "{d:?}");
        }
    }
    // What the message says works, and gives either of the two.
    let both = |r: &str| {
        let g = build(&format!(
            "(module t)\n(defpatch main []\n (let [card (component {{:out (td/textTOP :id \"t\")}}) x (td/replicatorCOMP :id \"x\" :master (ref {r}))] (outputs :x x)))"
        ));
        driver(&g, "x", "master")
    };
    assert_eq!([both("card"), both("(get card :out)")], ["main/card/@", "main/card/@/t"]);
    // Only a component is left to mean here, so its operator can be named although it has no options.
    let g = build(&text("(td/opviewerCOMP :id \"x\" :opviewer (ref b))"));
    assert_eq!((driver(&g, "x", "opviewer").as_str(), named(&g, "b").class.as_str()), ("main/b/@", "baseCOMP"));
}

#[test]
fn a_choice_or_a_list_of_components_still_asks_which_is_meant() {
    let two = |a: &str, b: &str, use_: &str| {
        format!("(let [a (component {a} (td/textTOP :id \"t\")) b (component {b} (td/noiseTOP :id \"n\")) {use_}] (outputs :x x))")
    };
    for (a, b) in [("", ""), (":class baseCOMP", ":class containerCOMP"), ("", ":class geometryCOMP")] {
        for one in ["(ref (if true a b))", "(ref (at [a b] 1))", "(ref (get (if true {:c a} {:c a}) :c))"] {
            let d = refused(&two(a, b, &format!("x (td/replicatorCOMP :id \"x\" :master {one})")));
            assert!(d.code == "E210" && d.message.contains("may mean the component"), "{a}|{b} {one}: {d:?}");
        }
    }
    let make = |use_: &str| build(&format!("(module t)\n(defpatch main []\n {})", two("", ":class geometryCOMP", use_)));
    // One meaning is left where only one of them fits, on a wire, and for a parameter that only the operator has.
    let g = make("x (td/nullTOP :id \"x\" :inputs [(if true a b)])");
    assert_eq!(named(&g, "x").inputs[0].as_ref().unwrap().src, "main/a/@");
    let g = make("x (td/selectTOP :id \"x\" :top (ref (if true a b)))");
    assert_eq!(driver(&g, "x", "top"), "main/a/@/t");
    let g = make("x (td/constantCHOP :id \"x\" :const0value (td-expr F32 :reads {:r (ref (if true a b))} :body (param :r :resolutionw)))");
    assert_eq!(driver(&g, "x", "const0value"), "op('a/t').par.resolutionw");
}

#[test]
fn a_type_that_hides_a_component_hides_no_ambiguity() {
    let program = |top: &str, body: &str| format!("(module t)\n{top}\n(defpatch main []\n (let [{body}] (outputs :x x)))");
    let refused = |t: &str| native_with(t, Level::References, &[], BTreeMap::new()).map(|_| ()).unwrap_err();
    let use_ = |r: &str| format!("x (td/replicatorCOMP :id \"x\" :master (ref {r}))");
    for options in ["", ":class baseCOMP"] {
        let card = format!("(defn card [] TOP (component {options} (td/textTOP :id \"t\")))");
        for body in [format!("c (card) {}", use_("c")), "c (card) m (ref c) x (td/replicatorCOMP :id \"x\" :master m)".to_string()] {
            let d = refused(&program(&card, &body));
            assert!(d.code == "E210" && d.message.contains("may mean the component"), "{options} {body}: {d:?}");
            assert!(d.fixes[0].message.contains("define-syntax") && d.fixes[0].message.contains("(get box :out)"), "{d:?}");
        }
        // Where only the operator fits, and on a wire, a function works as before.
        let g = build(&program(&card, "c (card) x (td/selectTOP :id \"x\" :top (ref c))"));
        assert_eq!(driver(&g, "x", "top"), "main/c/@/t");
        assert_eq!(
            named(&build(&program(&card, "c (card) x (td/nullTOP :id \"x\" :inputs [c])")), "x").inputs[0].as_ref().unwrap().src,
            "main/c/@"
        );
    }
    let mixed = "a (component (td/textTOP :id \"t\")) b (td/noiseTOP :id \"n\")";
    let d = refused(&program("", &format!("{mixed} {}", use_("(if true a b)"))));
    assert!(d.code == "E210" && d.message.contains("may mean the component"), "{d:?}");
    // Both ways out that the message names.
    let record = "(defn card [] {:out TOP} (component {:out (td/textTOP :id \"t\")}))";
    assert_eq!(driver(&build(&program(record, &format!("c (card) {}", use_("(get c :out)")))), "x", "master"), "main/c/@/t");
    let syntax = "(define-syntax card (syntax-rules () ((_) (component {:out (td/textTOP :id \"t\")}))))";
    assert_eq!(driver(&build(&program(syntax, &format!("c (card) {}", use_("c")))), "x", "master"), "main/c/@");
}

#[test]
fn a_component_can_be_named_by_its_id() {
    let g = build(
        "(module t)\n(defpatch main []\n (let [a (component :id \"deck\" (td/constantCHOP :id \"v\")) out (td/nullCHOP :id \"out\" :inputs [a])] (outputs :v out)))",
    );
    assert_eq!(named(&g, "deck/v").id, "main/deck/@/v");
    assert_eq!(named(&g, "out").inputs[0].as_ref().unwrap().src, "main/deck/@");
}

#[test]
fn mistakes_with_components_are_explained() {
    let one = |options: &str| refused(&format!("(let [a (component {options} (td/sphereSOP :id \"s\"))] (outputs :v a))"));
    for (options, code, text) in [
        (":class geometricCOMP", "E301", "geometryCOMP"),
        (":class sphereSOP", "E210", "holds no operators"),
        (":class fbxCOMP", "E210", "TouchDesigner decides what is in it"),
        (":class \"geometryCOMP\"", "E103", "without quotes"),
        (":class geometryCOMP :translatex 1.0", "E302", "no parameter"),
        (":class geometryCOMP :tx \"a\"", "E210", "geometryCOMP.tx"),
        (":class geometryCOMP :tx 0.0 :pars {:tx 1.0}", "E202", "two writers"),
        (":class geometryCOMP :class baseCOMP", "E202", "given twice"),
        (":class geometryCOMP :inputs []", "E211", "gets its connectors"),
        (":class geometryCOMP :as x [x (toggle true)]", "E202", "control already"),
        (":id \"\"", "E202", "cannot be empty"),
        ("[a (toggle true)] [b (toggle true)]", "E211", "expected `(component body)`"),
    ] {
        let d = one(options);
        assert_eq!(d.code, code, "{options}: {d:?}");
        assert!(format!("{d:?}").contains(text), "{options}: {d:?}");
    }
    let d = refused("(component :class containerCOMP (let [a (td/constantCHOP :id \"a\")] (outputs :a a)))");
    assert!(d.code == "E211" && d.message.contains("whole project"), "{d:?}");
    // Two components never become one, and one without a name is no guess.
    let d = refused(
        "(let [a (component :id \"x\" (td/constantCHOP :id \"s\")) b (component :id \"x\" (td/constantCHOP :id \"t\"))] (outputs :a a :b b))",
    );
    assert!(d.code == "E202" && d.message.contains("two components"), "{d:?}");
    let d = refused(
        "(let [x (component (td/constantCHOP :id \"s\")) b (component :id \"x\" (td/constantCHOP :id \"t\"))] (outputs :a x :b b))",
    );
    assert_eq!(d.code, "E202", "{d:?}");
    let d = refused("(let [a (component {:g (component :class geometryCOMP (td/sphereSOP :id \"s\"))})] (outputs :a (get a :g)))");
    assert!(d.code == "E103" && d.message.contains(":id"), "{d:?}");
    // Parameters of one component must not go in a circle, however long.
    let d = one(
        ":class geometryCOMP :as g :tx (td-expr F32 :reads {:g g} :body (param :g :ty)) :ty (td-expr F32 :reads {:g g} :body (param :g :tx))",
    );
    assert!(d.code == "E410" && d.message.contains("tx") && d.message.contains("ty"), "{d:?}");
    // The class of an operator inside does not make it the component.
    assert_eq!(
        refused(
            "(let [a (component :class geometryCOMP (td/sphereSOP :id \"s\")) r (td/renderTOP :id \"r\" :camera (ref a))] (outputs :r r))"
        )
        .code,
        "E210"
    );
}

#[test]
fn both_levels_build_the_same_components() {
    use tdl::optimizer::{OptLevel, Options};
    let text =
        SCENE.replace("(td/constantCHOP :id \"spin\")", "(td/mathCHOP :id \"spin\" :inputs [(td/constantCHOP :id \"k\")] :gain 1.0)");
    let at = |level| {
        let o = Options { level, ..Options::default() };
        ok(native_at(&text, Level::References, &o)).graph
    };
    let shape = |g: &Graph| {
        let own = |n: &&tdl::graph::Node| n.name.starts_with("stage");
        g.nodes.iter().filter(own).map(|n| (n.id.clone(), n.class.clone(), n.params.clone())).collect::<Vec<_>>()
    };
    let (a, b) = (at(OptLevel::O0), at(OptLevel::O1));
    assert_eq!(shape(&a), shape(&b));
}

#[test]
fn a_component_of_another_class_is_not_changed_in_place() {
    let g = build(SCENE);
    let mut w = World::new(&g);
    let other = build(&SCENE.replace("containerCOMP", "baseCOMP").replace(":w 640 :pars {:h 360}", ""));
    assert!(w.sync(&other, &Decisions::new()).is_err());
}

#[test]
fn components_come_out_of_functions_and_loops() {
    let g = build(
        r#"(module t)
(defn ball [[skin MAT] [r F32]] {:object (Ref td/geometryCOMP) :shape SOP}
  (let [geo (component :class geometryCOMP :material (ref skin) (td/sphereSOP :id "shape" :radx r))]
    {:object (ref geo) :shape geo}))
(defpatch main []
  (let [skin (td/constantMAT :id "skin")
        a (ball skin 1.0)
        b (ball skin 2.0)
        row (for [k ["x" "y"] :key k] (component :class geometryCOMP :id "obj" {:s (td/sphereSOP :id "s")}))
        view (td/renderTOP :id "view" :geometry (get b :object))
        one (td/renderTOP :id "one" :geometry (ref (at row 1)))]
    (outputs :view view :one one)))"#,
    );
    assert_eq!(driver(&g, "view", "geometry"), "main/b/geo/@");
    assert_eq!(driver(&g, "one", "geometry"), "main/row/s:y/obj/@");
    assert_eq!(g.nodes.iter().filter(|n| n.class == "geometryCOMP").count(), 4);
    let d = refused("(let [x (external \"a\" geometryCOMP)] (outputs :x x))");
    assert!(d.fixes.iter().any(|f| f.message.contains("td/geometryCOMP")), "{d:?}");
}

/// Programs from before components had options. Each of them was accepted.
#[test]
fn components_in_records_and_lists_keep_working() {
    let comp = |n: &str| format!("(component (td/constantTOP :id \"{n}\"))");
    let names = format!("a {} b {} op (td/constantTOP :id \"op\")", comp("x"), comp("y"));
    for (value, use_, want) in [
        ("[{:g a} {:g b}]", "(get (at v 1) :g)", "main/b/@"),
        ("(if true {:g a} {:g b})", "(get v :g)", "main/a/@"),
        ("[{:p a :q op} {:p op :q a}]", "(get (at v 1) :q)", "main/a/@"),
        ("[a b op]", "(at v 0)", "main/a/@"),
        ("(concat [a] [op])", "(at v 1)", "main/op"),
        ("(filter (fn [x] true) [a b])", "(at v 1)", "main/b/@"),
        ("(assert true \"m\" a)", "v", "main/a/@"),
    ] {
        let g = build(&format!(
            "(module t)\n(defpatch main []\n (let [{names} v {value} out (td/nullTOP :id \"out\" :inputs [{use_}])] (outputs :o out)))"
        ));
        assert_eq!(named(&g, "out").inputs[0].as_ref().unwrap().src, want, "{value}");
    }
    // A component may give a number, which then counts like any other.
    let t = "(module t)\n(defpatch main [[x (Signal F32)]]\n (let [a (component (* x 2.0)) v [a 0] w (+ (at v 0) 1)] (outputs :w w)))";
    ok(native_with(t, Level::References, &[], BTreeMap::new()));
    // Two components with controls in one record would become one.
    let one = |c: &str| format!("(component [{c} (slider 0.5 0.0 1.0)] (td/constantCHOP :id \"{c}\" :const0value {c}))");
    let d = refused(&format!("(let [r {{:a {} :b {}}}] (outputs :o (get r :a) :p (get r :b)))", one("s"), one("t")));
    assert_eq!(d.code, "E202", "{d:?}");
    // A custom parameter that no catalog knows is read where it always was.
    let g = build(
        "(module t)\n(defpatch main []\n (let [a (component (external \"ui\" td/containerCOMP)) c (td/constantCHOP :id \"c\" :const0value (td-expr F32 :reads {:p (ref a)} :body (param :p :Speed)))] (outputs :c c)))",
    );
    assert_eq!(driver(&g, "c", "const0value"), "op('ui').par.Speed");
    // A component with controls may have it as well, however it is written.
    for options in ["[gain (slider 1.0 0.0 2.0)]", ":class baseCOMP"] {
        let d = refused(&format!(
            "(let [a (component {options} (external \"ui\" td/containerCOMP)) c (td/constantCHOP :id \"c\" :const0value (td-expr F32 :reads {{:p (ref a)}} :body (param :p :Speed)))] (outputs :c c))"
        ));
        assert!(d.code == "E210" && d.message.contains("may mean the component"), "{options}: {d:?}");
    }
}

#[test]
fn references_to_components_reach_functions_and_loops() {
    let f = "(defn view [[gs (List (Ref td/geometryCOMP))]] TOP (td/renderTOP :id \"v\" :geometry (at gs 1)))
(defn any [[gs (List (Ref OP))]] COMP (td/opviewerCOMP :id \"v\" :opviewer (at gs 0)))";
    let geo = "g (component :class geometryCOMP (td/sphereSOP :id \"s\")) h (component :class geometryCOMP (td/sphereSOP :id \"s\"))";
    let run = |body: &str| {
        native_with(&format!("(module t)\n{f}\n(defpatch main []\n (let [{geo} {body})"), Level::References, &[], BTreeMap::new())
    };
    let g = ok(run("w (view [(ref g) (ref h)])] (outputs :w w))")).graph;
    assert_eq!(driver(&g, "w_v", "geometry"), "main/h/@");
    // Both meanings fit, also when the list was made before.
    for body in ["w (any [(ref g)])] (outputs :w w))", "l [(ref g)] w (any l)] (outputs :w w))"] {
        assert_eq!(code(run(body)), "E210", "{body}");
    }
    let g = ok(run("w (td/renderTOP :id \"w\" :geometry (assert true \"m\" (ref g)))] (outputs :w w))")).graph;
    assert_eq!(driver(&g, "w", "geometry"), "main/g/@");
    let g = ok(run("row (map (fn [k] (component :class geometryCOMP :id k {:s (td/sphereSOP :id \"s\")})) [\"p\" \"q\"]) w (td/renderTOP :id \"w\" :geometry (ref (at row 1)))] (outputs :w w))")).graph;
    assert_eq!(driver(&g, "w", "geometry"), "main/q/@");
}

#[test]
fn reads_through_a_component_are_checked_and_controls_close_no_circle() {
    let read = |body: &str| {
        let t = format!(
            "(let [a (component (td/constantCHOP :id \"s\")) c (td/constantCHOP :id \"c\" :const0value (td-expr F32 :reads {{:g (ref a)}} :body {body}))] (outputs :c c))"
        );
        native_with(&format!("(module t)\n(defpatch main []\n {t})"), Level::References, &[], BTreeMap::new())
    };
    let n = ok(read("(param :g :const0value)"));
    assert!(!n.logical.warnings.iter().any(|w| w.message.contains("not described")), "{:?}", n.logical.warnings);
    assert_eq!(code(read("(+ (param :g :const0valeu) (channel :g 0))")), "E302");
    // The material follows a control of the object that wears it.
    let wears = |colour: &str| {
        format!(
            "(let [a (component :class geometryCOMP :as self [hue (slider 0.5 0.0 1.0)] :tx (td-expr F32 :body hue)\n   :material (ref (td/constantMAT :id \"m\" :colorr {colour})) (td/sphereSOP :id \"s\"))] (outputs :o a))"
        )
    };
    let g = build(&format!("(module t)\n(defpatch main []\n {})", wears("hue")));
    assert_eq!((driver(&g, "a", "material").as_str(), driver(&g, "m", "colorr").as_str()), ("main/m", "op('a').par.Hue"));
    // So may a colour follow another parameter of the object, but not what the object looks like as a whole.
    build(&format!("(module t)\n(defpatch main []\n {})", wears("(td-expr F32 :reads {:g self} :body (param :g :tx))")));
    let round = wears("(td-expr F32 :reads {:g self} :body (param :g :ty))").replace(
        ":tx (td-expr F32 :body hue)",
        ":ty (td-expr F32 :reads {:g self} :body (param :g :tz)) :tz (td-expr F32 :reads {:g self} :body (param :g :ty))",
    );
    assert_eq!(refused(&round).code, "E410");
}

/// A shape that is drawn, in a component that holds nothing else.
const DRAWN: &str = "(module t)\n(defpatch main []\n (let [cam (td/cameraCOMP :id \"cam\")\n   ball (component :class geometryCOMP :initial :empty :flags {:render true} (td/sphereSOP :id \"s\" :flags {:render true :display true}))\n   view (td/renderTOP :id \"view\" :camera (ref cam) :geometry (ref ball))]\n  (outputs :v view)))";

fn told(text: &str) -> Vec<(String, String)> {
    let n = ok(native_with(text, Level::References, &[], BTreeMap::new()));
    n.logical.warnings.iter().filter(|w| w.code == "W320").map(|w| (w.message.clone(), w.fixes[0].message.clone())).collect()
}

#[test]
fn flags_are_fields_beside_the_parameters() {
    let g = build(DRAWN);
    let keys = |n: &str| named(&g, n).params.keys().filter(|k| k.starts_with('@')).cloned().collect::<Vec<_>>();
    assert_eq!(keys("ball"), ["@flag.render", "@initial"]);
    assert_eq!(keys("ball/s"), ["@flag.display", "@flag.render"]);
    assert_eq!((driver(&g, "ball/s", "@flag.render"), driver(&g, "ball", "@initial")), ("true".into(), "\"empty\"".into()));
    // What the program does not name has no field, so nothing compares or writes it.
    assert!(keys("cam").is_empty() && keys("view").is_empty());
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    // A flag follows the program in place, and one that is no longer named is given back.
    let off = build(&DRAWN.replace(":display true", ":display false"));
    let p = ok(w.sync(&off, &Decisions::new()));
    assert_eq!(p.operations.iter().map(|o| o.change().unwrap().0).collect::<Vec<_>>(), ["par.@flag.display"]);
    assert!(p.approvals_required.is_empty(), "{:?}", p.approvals_required);
    let none = build(&DRAWN.replace(" :display true", ""));
    assert!(ok(w.sync(&none, &Decisions::new())).operations.is_empty());
}

#[test]
fn mistakes_with_flags_are_explained() {
    let one = |class: &str, flags: &str| {
        refused(&format!("(let [k (td/constantCHOP :id \"k\") a (td/{class} :id \"a\" :flags {flags})] (outputs :v a))"))
    };
    for (class, flags, code, text) in [
        ("nullTOP", "{:render true}", "E302", "a nullTOP has no flag `render`"),
        ("nullCHOP", "{:allow-cooking false}", "E302", "Only COMPs can disable"),
        ("nullSOP", "{:rendr true}", "E302", "did you mean `:render`"),
        ("nullCOMP", "{:allowCooking false}", "E302", "did you mean `:allow-cooking`"),
        ("nullSOP", "{:render 1}", "E210", "Bool"),
        ("nullSOP", "[:render true]", "E103", "a record of switches"),
        ("nullSOP", "(if true {:lock true} {:lock false})", "E103", "written out as a record"),
        ("nullSOP", "{:render (> (channel k 0) 0.5)}", "", "what changes while it runs is a parameter"),
    ] {
        let d = one(class, flags);
        assert!((code.is_empty() || d.code == code) && format!("{d:?}").contains(text), "{class} {flags}: {d:?}");
    }
    let d = refused("(let [a (component :initial :full (td/sphereSOP :id \"s\"))] (outputs :v a))");
    assert!(d.code == "E103" && d.message.contains(":initial :empty"), "{d:?}");
    assert_eq!(refused("(component :initial :empty (let [a (td/constantCHOP :id \"a\")] (outputs :a a)))").code, "E211");
    let d = refused("(let [a (td/geometryCOMP :id \"a\" :initial :empty)] (outputs :v a))");
    assert!(d.fixes[0].message.contains("(component :class geometryCOMP :initial"), "{d:?}");
    // The help does not name this family, so it is a warning.
    let t = "(module t)\n(defpatch main []\n (let [a (td/phongMAT :id \"a\" :flags {:lock true})] (outputs :a a)))";
    let n = ok(native_with(t, Level::References, &[], BTreeMap::new()));
    assert!(n.logical.warnings.iter().any(|w| w.code == "W312" && w.message.contains("phongMAT has the flag `lock`")));
}

#[test]
fn an_object_of_which_nothing_or_too_much_is_drawn_is_reported() {
    assert!(told(DRAWN).is_empty());
    let v = told(&DRAWN.replace(" :flags {:render true :display true}", ""));
    assert!(v.len() == 1 && v[0].0.contains("may stay invisible") && v[0].1.contains(":render true"), "{v:?}");
    let v = told(&DRAWN.replace(" :initial :empty", ""));
    assert!(v.len() == 1 && v[0].0.contains("torus") && v[0].1.contains(":initial :empty"), "{v:?}");
    // Only a renderer decides what is drawn. Another reference, such as a parent or something to look at, does not.
    let looks = DRAWN
        .replace(" :flags {:render true :display true}", "")
        .replace(":id \"cam\")", ":id \"cam\" :lookat (ref ball))")
        .replace(":geometry (ref ball)", "");
    let looks = looks
        .replace("(let [cam (td/cameraCOMP :id \"cam\" :lookat (ref ball))\n   ball", "(let [ball")
        .replace("view (td", "cam (td/cameraCOMP :id \"cam\" :lookat (ref ball)) view (td");
    assert!(looks.contains(":lookat") && told(&looks).is_empty(), "{looks}");
    // Somebody who names the flag has decided, and nothing is drawn that no Render TOP looks at.
    assert!(told(&DRAWN.replace(":render true :display true", ":render false")).is_empty());
    assert!(told(&DRAWN.replace(" :flags {:render true :display true}", "").replace(":geometry (ref ball)", "")).is_empty());
}

#[test]
fn a_direct_reference_draws_a_component_as_well() {
    let hidden = DRAWN.replace(" :flags {:render true :display true}", "").replace(
        "view (td",
        "other (component :class geometryCOMP :initial :empty :flags {:render true} (td/boxSOP :id \"x\" :flags {:render true}))\n   view (td",
    );
    let draws = |what: &str| told(&hidden.replace(":geometry (ref ball)", &format!(":geometry {what}")));
    let want = draws("(ref ball)");
    assert_eq!(want.len(), 1);
    for what in [
        "(direct ball)",
        "[(ref ball) (ref other)]",
        "[(direct ball) (ref other)]",
        "[(direct other) (ref ball)]",
        "[(ref other) (direct ball)]",
    ] {
        assert_eq!(draws(what), want, "{what}");
    }
    assert!(draws("(direct other)").is_empty());
}

#[test]
fn flags_mean_the_same_at_both_levels() {
    use tdl::optimizer::{OptLevel, Options};
    // Two operators in a row and two equal ones, which the optimizer would join if the compiler had made them.
    let t = "(module t)\n(defpatch main []\n (let [k (td/constantCHOP :id \"k\") a (td/mathCHOP :id \"a\" :inputs [k] :gain 2.0 :flags {:bypass true}) b (td/mathCHOP :id \"b\" :inputs [a] :gain 2.0)\n   c (td/mathCHOP :id \"c\" :inputs [k] :gain 2.0 :flags {:lock true}) d (td/mathCHOP :id \"d\" :inputs [k] :gain 2.0)] (outputs :b b :c c :d d)))";
    let at = |level| ok(native_at(t, Level::References, &Options { level, ..Options::default() })).graph;
    let (a, b) = (at(OptLevel::O0), at(OptLevel::O1));
    assert_eq!(a.all_fields(), b.all_fields());
    assert_eq!(a.nodes.len(), 5);
}

#[test]
fn the_simulator_knows_what_flags_do() {
    let at = |flags: &str| {
        let g = build(&format!(
            "(module t)\n(defpatch main []\n (let [k (td/constantCHOP :id \"k\" :const0value 3.0) a (td/mathCHOP :id \"a\" :inputs [k] :gain 2.0 {flags})] (outputs :a a)))"
        ));
        let v = tdl::native_sim::NativeSim::new(&g, target()).step(&BTreeMap::new(), 1.0 / 60.0)["main/a"].clone();
        v.f32()
    };
    assert_eq!((at(""), at(":flags {:viewer true}"), at(":flags {:bypass true}")), (Some(6.0), Some(6.0), Some(3.0)));
    assert_eq!((at(":flags {:bypass false}"), at(":flags {:lock true}")), (Some(6.0), None));
}

#[test]
fn the_other_formats_say_what_they_cannot_hold() {
    let t = "(module t)\n(defpatch main []\n (let [k (td/constantCHOP :id \"k\" :flags {:lock true})] (outputs :k k)))";
    let g = build(t);
    let mut w = World::new(&g);
    ok(w.sync(&g, &Decisions::new()));
    let d = tdl::tdxn::export(&w.live, "test", target()).unwrap_err();
    assert!(d.code == "E460" && d.message.contains(":flags"), "{d:?}");
}

#[test]
fn an_import_keeps_flags_that_change_a_result() {
    use serde_json::json;
    use tdl::snapshot::{Object, Snapshot};
    let object = |n: &str, c: &str, flags: &[(&str, bool)]| Object {
        name: n.into(),
        class: c.into(),
        handle: Some(n.into()),
        defaults_observed: true,
        flags: flags.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        ..Object::default()
    };
    let mut s = Snapshot::empty("/project1/x", "p1", "s1", "2025.33550");
    s.objects = vec![
        object("a", "constantCHOP", &[("bypass", false), ("lock", true), ("viewer", true), ("allowCooking", true)]),
        object("b", "baseCOMP", &[("bypass", false), ("allowCooking", false)]),
        object("c", "constantCHOP", &[("bypass", false), ("lock", false), ("display", true), ("allowCooking", true)]),
        object("hidden", "geometryCOMP", &[("render", false), ("display", false)]),
        object("shape", "boxSOP", &[("render", false)]),
    ];
    s.objects[0].opaque = json!({"flags": ["lock"]});
    let i = ok(tdl::import::import(&s, "imported", "main", target()));
    assert!(i.source.contains("(td/constantCHOP :id \"a\" :flags {:lock true})"), "{}", i.source);
    assert!(
        i.source.contains("(td/baseCOMP :id \"b\" :flags {:allow-cooking false})") && i.source.contains("(td/constantCHOP :id \"c\")"),
        "{}",
        i.source
    );
    assert!(i.source.contains(":id \"hidden\" :flags {:render false}") && i.source.contains("(td/boxSOP :id \"shape\")"), "{}", i.source);
    assert!(!i.report.iter().any(|r| r.contains("uninterpreted")), "{:?}", i.report);
    let g = build(&i.source);
    // The network already is what the source says.
    let ids = s.ids();
    for o in &s.objects {
        let n = named(&g, &o.name);
        let have = s.fields(o, &ids, target());
        for (k, v) in g.fields(n).iter().filter(|f| f.0.starts_with("par.")) {
            assert_eq!(tdl::plan::observed(o, &have, k).as_ref(), Some(v), "{}.{k}", o.name);
        }
    }
}

/// A shared bus that an operator two components deep reads, next to one at the top. `BUS` says how.
const BUS: &str = r#"(module t)
(defpatch main []
  (let [top (td/constantCHOP :id "top" :const0value 1.0)
        score (component {:bus (td/constantCHOP :id "bus" :const0value 2.0)})
        stage (component
                (let [deep (component (let [pick (td/selectCHOP :id "pick" :chops BUS)] pick))]
                  deep))]
    (outputs :v stage)))"#;

fn bus(how: &str) -> Graph {
    build(&BUS.replace("BUS", how))
}

/// The names that the parameter holds in TouchDesigner, and the operators that only lead something into a component.
fn picks(g: &Graph) -> (Vec<String>, Vec<&str>) {
    let ids = named(g, "stage/deep/pick").params["chops"].sources();
    let mut entries: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).filter(|n| n.contains("/in_")).collect();
    entries.sort();
    (ids.iter().map(|id| relative("stage/deep/pick", &g.name_of(id))).collect(), entries)
}

#[test]
fn a_direct_reference_names_the_operator_itself() {
    assert_eq!(picks(&bus("(direct top)")), (vec!["../../top".into()], vec![]));
    let g = bus("(direct (get score :bus))");
    assert_eq!(picks(&g), (vec!["../../score/bus".into()], vec![]));
    // Nothing leaves the component of the source either.
    assert!(named(&g, "stage").inputs.is_empty() && g.nodes.iter().all(|n| !n.name.starts_with("score/out_")));
    // The same source both ways, apart and in one list: the mark belongs to one of them.
    assert_eq!(picks(&bus("(ref top)")), (vec!["in_top".into()], vec!["stage/deep/in_top", "stage/in_top"]));
    let both = |how: &str, want: [&str; 2]| {
        let g = bus(how);
        let (names, entries) = picks(&g);
        assert_eq!((names, entries.len()), (want.map(String::from).to_vec(), 2), "{how}");
    };
    both("[(direct top) (ref top)]", ["../../top", "in_top"]);
    both("[(ref (get score :bus)) (direct top)]", ["in_score_bus", "../../top"]);
    let g = bus("(for [x [(get score :bus) top] :key (op-id x)] (direct x))");
    assert_eq!(picks(&g), (vec!["../../score/bus".into(), "../../top".into()], vec![]));
}

#[test]
fn without_a_border_direct_is_ref() {
    let near = |how: &str| {
        let text = r#"(module t)
(defpatch main []
  (let [a (td/constantCHOP :id "a") box (component {:x a}) s (td/selectCHOP :id "s" :chops (HOW a))
        m (td/geometryCOMP :id "m") c (td/geometryCOMP :id "c" :clone (HOW m) :instanceop (HOW (td/nullCHOP :inputs [a])))]
    (outputs :s s :c c)))"#;
        let g = build(&text.replace("HOW", how));
        (g.fingerprint(), g)
    };
    assert_eq!(near("direct"), near("ref"));
    // No border leads a component, so nothing changes there.
    let joint = |how: &str| {
        build(&format!(
            r#"(module t)
(defpatch main [] (let [b (td/nullCOMP :id "b") l (component (td/nullCOMP :id "j" :parentxformsrc "specify" :parentobject ({how} b)))] (outputs :l l)))"#
        ))
    };
    assert_eq!(joint("direct"), joint("ref"));
}

#[test]
fn both_levels_keep_a_direct_reference() {
    let at = |level| {
        let o = tdl::optimizer::Options { level, ..Default::default() };
        ok(native_at(&BUS.replace("BUS", "[(direct top) (ref (get score :bus))]"), Level::References, &o)).graph
    };
    assert_eq!(network(&at(tdl::optimizer::OptLevel::O0)), network(&at(tdl::optimizer::OptLevel::O1)));
}

#[test]
fn a_direct_reference_stands_only_in_a_parameter() {
    let first = |body: &str| {
        let text = format!(
            "(module t)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\") far (external \"far\" CHOP) box (component {{:x a}}) one (component (td/nullCHOP :id \"o\"))]\n (outputs :v {body})))"
        );
        native_with(&text, Level::Open, &[], BTreeMap::new()).err().unwrap_or_else(|| panic!("{body} is taken"))
    };
    let null = |x: &str| format!("(td/nullCHOP :id \"n\" {x})");
    let constant = |x: &str| format!("(td/constantCHOP :id \"n\" :const0value {x})");
    for (body, fix) in [
        (constant("(td-expr F32 :reads {:s (direct a)} :body (channel :s 0))"), "(ref x)"),
        (constant("(td-expr F32 :reads {:s (direct box)} :body (param :s :Gain))"), "(ref x)"),
        (constant("(opaque :expression \"{s}[0]\" :reads {:s (direct a)})"), "(ref x)"),
        (constant("(bind (param (direct a) :const0value))"), "(ref x)"),
        (constant("(bind (direct a))"), "(param (ref x) :Name)"),
        (constant("(channel (direct a) 0)"), "without `ref` or `direct`"),
        (constant("(export (direct a))"), "(export (channel op"),
        (constant("(export (channel (direct a) 0))"), "without `ref` or `direct`"),
        (null(":inputs [(direct a)]"), "without `ref` or `direct`"),
        ("(direct a)".into(), "(ref x)"),
        ("(td/selectCHOP :id \"n\" :chops (direct far))".into(), "(ref (external ...))"),
        ("(td/selectCHOP :id \"n\" :chops (direct (external \"other\" CHOP)))".into(), "(ref (external ...))"),
    ] {
        let d = first(&body);
        assert_eq!(d.code, "E210", "{body}: {d}");
        assert!(d.fixes.iter().any(|f| f.message.contains(fix)), "{body}: {d:?}");
    }
    assert!(first("(td/selectCHOP :id \"n\" :chops (direct 1.0))").message.contains("`direct` takes an operator"));
    assert_eq!(first("(with (direct one) :tx 1.0)").code, "E211");
}

#[test]
fn a_direct_reference_follows_the_new_name_of_its_source() {
    let g = bus("[(direct (get score :bus)) (direct top)]");
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    let named = |w: &mut World| w.object("main/stage/@/deep/@/pick").params["chops"].clone();
    let before = named(&mut w);
    w.object("main/score/@/bus").name = "score/tempo".into();
    w.object("main/top").name = "first".into();
    // The logical value holds identities, so nothing is left to do and nothing is an edit of the parameter.
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    assert_eq!(named(&mut w), before);
    // The program gives it another name.
    let mut w = World::new(&g);
    let text = BUS.replace("BUS", "[(direct (get score :bus)) (direct top)]").replace(":id \"bus\"", ":id \"bus\" :named \"tempo\"");
    let g = build(&text);
    assert_eq!(picks(&g).0, ["../../score/tempo", "../../top"]);
    ok(w.sync(&g, &Decisions::new()));
    assert_eq!(w.object("main/score/@/bus").name, "score/tempo");
    assert_eq!(named(&mut w)["value"], "score/tempo top");
}

#[test]
fn a_program_may_change_from_ref_to_direct() {
    let mut w = World::new(&bus("(ref top)"));
    w.edit("main/top", "const0value", 7.0);
    let p = ok(w.sync(&bus("(direct top)"), &Decisions::new()));
    let deleted =
        p.operations.iter().filter_map(|o| if let tdl::plan::Operation::DeleteNode { id, .. } = o { Some(id.as_str()) } else { None });
    assert_eq!(deleted.collect::<std::collections::BTreeSet<_>>(), ["main/stage/@/deep/@/in/top", "main/stage/@/in/top"].into());
    assert_eq!(w.value("main/top", "const0value"), 7.0);
    // And back again.
    let p = ok(w.sync(&bus("(ref top)"), &Decisions::new()));
    assert_eq!((p.changes()["delete"], p.created().len()), (0, 2));
    // What a person hung on an In operator is not taken away with it.
    w.live.objects.push(tdl::snapshot::Object {
        name: "stage/deep/mine".into(),
        class: "nullCHOP".into(),
        handle: Some("u1".into()),
        inputs: vec![serde_json::json!({"src": "stage/deep/in_top", "out": 0})],
        ..Default::default()
    });
    assert_eq!(code(w.sync(&bus("(direct top)"), &Decisions::new())), "E731");
}
