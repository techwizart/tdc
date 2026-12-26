//! Networks that go out and come back: components, their borders, controls, flags and references. The host is a model.
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::graph::{CONTROLS, Driver, Graph, border};
use tdl::import::{Imported, import, reexport};
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::plan::{Operation, Request, build};
use tdl::snapshot::Snapshot;
use tdl::sync::Decisions;
use tdl::tdxn;

fn at(text: &str, level: OptLevel) -> Graph {
    ok(native_at(text, Level::References, &Options { level, ..Options::default() }).map_err(|mut d| {
        d.message += &format!("\n{text}");
        d
    }))
    .graph
}

fn program(body: &str) -> String {
    format!("(module t)\n(defpatch main []\n  {body})")
}

/// Plan that would make `live` equal to `g`, with the names as the only identity.
#[track_caller]
fn difference(g: &Graph, live: &Snapshot) -> Vec<Operation> {
    let mut live = live.clone();
    live.synthetic_identity = true;
    tdxn::assume_identity(&mut live, g);
    let g = tdl::sync::steady(g, None, &live);
    let none = BTreeSet::new();
    ok(build(&Request { graph: &g, live: &live, target: target(), deletes: &none, approvals: &none })).operations
}

/// Sends a program to the model, imports what stands there and expects the same network from the imported source, at both levels.
#[track_caller]
fn round(text: &str) -> (Imported, Snapshot) {
    let w = World::new(&at(text, OptLevel::O0));
    let i = again(&w.live);
    (i, w.live)
}

#[track_caller]
fn again(live: &Snapshot) -> Imported {
    let i = ok(import(live, "imported", "main", target()));
    assert_eq!(&ok(reexport(&i.overlay)), live);
    for level in [OptLevel::O0, OptLevel::O1] {
        let g = at(&i.source, level);
        let d = difference(&g, live);
        assert!(d.is_empty(), "{d:#?}\n{}", i.source);
    }
    i
}

/// Nothing was left out and every component came back as one.
#[track_caller]
fn whole(i: &Imported, live: &Snapshot) {
    let g = at(&i.source, OptLevel::O0);
    let left = |o: &&tdl::snapshot::Object| g.nodes.iter().all(|n| n.name != o.name);
    let names: Vec<&str> = live.objects.iter().filter(left).map(|o| o.name.as_str()).collect();
    assert!(names.is_empty(), "missing {names:?}\n{}\n{:#?}", i.source, i.report);
    for o in &live.objects {
        assert_eq!(g.nodes.iter().find(|n| n.name == o.name).map(|n| Some(n.id.clone())), Some(o.logical_id.clone()), "{}", i.source);
    }
    assert!(!i.report.iter().any(|l| l.contains("taken apart")), "{:#?}", i.report);
}

const BOX: &str = r#"(let [a (td/constantCHOP :id "a" :const0value 1.0)
        b (td/constantCHOP :id "b" :const0value 2.0)
        box (component
              (let [x (td/nullCHOP :id "x" :inputs [b])
                    inner (component (let [m (td/mathCHOP :id "m" :inputs [x a]) a2 (td/nullCHOP :id "a" :inputs [m])] {:m m :a a2}))]
                {:x x :m (get inner :m) :a (get inner :a)}))
        out (td/mathCHOP :id "out" :inputs [(get box :m) (get box :x) a (get box :a)])]
    (outputs :v out))"#;

#[test]
fn nested_components_come_back_as_components() {
    let (i, live) = round(&program(BOX));
    whole(&i, &live);
    for part in ["(component :id \"box\"", "(component :id \"inner\"", ":inner--m (get inner :m)", "(td/nullCHOP :id \"x\" :inputs [b])"] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
    // The operators at the borders are made by the compiler and are not in the source.
    assert!(!i.source.contains("inCHOP") && !i.source.contains("outCHOP"), "{}", i.source);
}

/// Every word that the compiler reads as its own can be the name of an operator, of a reader and of a control. The import knows the same words.
#[test]
fn words_of_the_language_are_names_in_a_network() {
    let all = tdl::expand::SPECIAL.iter().chain(tdl::builtins::NAMES).chain(&["slider", "color", "text", "file"]).chain(&["true", "false"]);
    let words: Vec<&str> = all.copied().filter(|w| tdl::graph::valid_name(w)).collect();
    assert!(words.len() > 50, "{words:?}");
    let one = |(i, w): (usize, &&str)| {
        let from = if i == 0 { "start".to_string() } else { format!("n{}", i - 1) };
        format!("n{i} (td/mathCHOP :id \"{w}\" :inputs [{from}] :gain (channel {from} 0))")
    };
    let chain: Vec<String> = words.iter().enumerate().map(one).collect();
    let controls: Vec<String> = ["min", "let", "ref", "text"].iter().map(|w| format!("{w} (slider 0.5 0.0 1.0)")).collect();
    let text = format!(
        "(let [start (td/constantCHOP :id \"start\") {} box (component :id \"box\" [{}] (td/nullCHOP :id \"in_box\" :inputs [n0]))] (outputs :v n{} :box box))",
        chain.join(" "),
        controls.join(" "),
        words.len() - 1
    );
    let (i, live) = round(&program(&text));
    whole(&i, &live);
    // Parameters that the compiler reserves are written apart, and come back.
    let (i, _) = round(&program("(outputs :v (td/midiinCHOP :id \"m\" :pars {:id \"3\"}))"));
    assert!(i.source.contains(":pars {:id \"3\"}"), "{}", i.source);
}

#[test]
fn a_control_never_hides_an_operator_that_the_source_had_to_name_anew() {
    // `if` is a word of the language and two operators are called `x`, so the source calls them `if-op`, `x` and `box--x`.
    let text = r#"(let [cond (td/constantCHOP :id "if" :const0value 1.0)
            x (td/constantCHOP :id "x" :const0value 2.0)
            box (component :id "box" [if-op (slider 0.5 0.0 1.0) box--x (slider 0.25 0.0 1.0)]
                  (let [inner (td/mathCHOP :id "x" :inputs [cond x] :gain if-op :postoff box--x)] inner))]
        (outputs :v (td/nullCHOP :id "out" :inputs [box])))"#;
    let (i, live) = round(&program(text));
    whole(&i, &live);
    assert!(i.source.contains("if-op (td/constantCHOP :id \"if\"") && i.source.contains("box--x (td/mathCHOP"), "{}", i.source);
}

const STAGE: &str = r#"(let [skin (td/constantMAT :id "skin")
        movie (td/constantTOP :id "movie")
        stage (component :class containerCOMP :w 640 :pars {:h 360} :flags {:viewer true}
                 [:page "Sound" gain (slider 0.5 0.0 2.0 :help "how \"loud\"") :header "Look" steps (slider 3 1 8) on-air (toggle true)
                  look (choice "add" ["add" "sub"]) tint (color 1.0 0.4 0.2 :enable on-air) go (button) note (text "hi" :label "A note") what (pick TOP)]
                (let [cam (td/cameraCOMP :id "cam" :tz 5.0)
                      ball (component :class geometryCOMP :initial :empty :material (ref skin) :flags {:render true}
                             (td/sphereSOP :id "shape" :flags {:render true :display true}))
                      ring (component :class geometryCOMP {:shape (td/circleSOP :id "shape")})
                      fb (td/feedbackTOP :id "fb" :inputs [movie] :top (ref movie))
                      view (td/renderTOP :id "view" :camera (ref cam) :geometry [(ref ball) (ref ring)] :flags {:bypass false})]
                  {:view view :fb fb}))
        look (td/compositeTOP :id "look" :inputs [(get stage :view) (get stage :fb)])]
    (outputs :image look))"#;

#[test]
fn class_parameters_controls_flags_and_scenes_come_back() {
    let (i, live) = round(&program(STAGE));
    whole(&i, &live);
    for part in [
        ":class containerCOMP",
        ":id \"ball\" :class geometryCOMP ",
        ":initial :empty",
        ":geometry [(ref ball) (ref ring)]",
        ":page \"Sound\" gain (slider 0.5 0.0 2.0 :help \"how \\\"loud\\\"\") :header \"Look\"",
        "on-air (toggle true)",
        ":enable on-air",
        ":flags {:viewer true}",
        ":flags {:bypass false}",
    ] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
}

#[test]
fn values_that_a_program_gives_to_controls_come_back() {
    let (i, live) = round(
        r#"(module t)
(defn voice [] component
  (component [gain (slider 1.0 0.0 2.0) tint (color 1.0 0.5 0.0) look (choice "a" ["a" "b"] :labels ["One" "Two"])
              points (sequence 2 [pos (xy 0.0 0.0) on (toggle true) weight (slider 1.0 0.0 2.0 :enable on)]) hook (python)]
    (td/constantCHOP :id "level" :const0value gain :const1value (get (get (at points 1) :pos) :y) :const2value (get tint :g))))
(defpatch main []
  (let [src (td/constantCHOP :id "src")
        a (voice)
        b (with (voice) :gain 0.25 :look "b" :points [{:weight 0.5} {:pos [1.0 (channel src 0)]} {:on false}])
        c (with (voice) :gain (bind (param (ref a) :Gain)) :tint [0.5 0.25 (td-expr F32 :reads {:b (ref b)} :body (param :b :Gain))])
        d (td/baseCOMP :id "d" :clone (ref a) :gain 1.5)
        deck (component [main-gain (slider 0.5 0.0 1.0)] (let [left (with (voice) :gain main-gain)] left))]
    (outputs :a a :b b :c c :d d :deck deck)))"#,
    );
    whole(&i, &live);
    for part in ["sequence 2", "(python)", ":labels [\"One\" \"Two\"]", ":Gain 0.25"] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
}

#[test]
fn a_clone_with_controls_of_its_own_keeps_them() {
    let (i, live) = round(
        r#"(module t) (defpatch main []
  (let [a (component [gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain))
        b (component :clone (ref a) [size (slider 3 1 8)] (td/constantCHOP :id "c" :const0value size))
        c (component :clone (ref (external "/project1/other" COMP)) [size (slider 3 1 8)] (td/constantCHOP :id "c" :const0value size))]
    (outputs :a a :b b :c c)))"#,
    );
    whole(&i, &live);
    assert_eq!(i.source.matches("(slider 3 1 8)").count(), 2, "{}", i.source);
}

#[test]
fn a_clone_without_the_controls_of_its_master_does_not_get_them_by_an_import() {
    let text = r#"(module t) (defpatch main []
  (let [a (component [gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain)) b (td/baseCOMP :id "b" :clone (ref a))] (outputs :a a :b b)))"#;
    let (i, mut live) = round(text);
    assert!(i.source.contains(":clone (ref a)"), "{}", i.source);
    // As a network looks that an earlier version sent.
    live.objects.iter_mut().find(|o| o.name == "b").unwrap().params.remove(CONTROLS);
    let i = again(&live);
    assert!(i.source.contains(":clone (keep-observed)"), "{}", i.source);
    assert!(i.report.iter().any(|l| l.contains("its master has other controls")), "{:?}", i.report);
}

#[test]
fn operators_may_name_the_component_around_them() {
    let body = r#"(let [ball (component :class geometryCOMP :as self {:cam (td/cameraCOMP :id "cam" :lookat (ref self))})
        view (td/renderTOP :id "view" :camera (ref (get ball :cam)) :geometry (ref ball))] (outputs :v view))"#;
    let (i, live) = round(&program(body));
    whole(&i, &live);
    assert!(i.source.contains(":as ball-self") && i.source.contains(":lookat (ref ball-self)"), "{}", i.source);
    // In a parameter of its own the language has no word for the component, so the value is kept.
    let mut odd = live;
    let ball = odd.objects.iter_mut().find(|o| o.name == "ball").unwrap();
    ball.params.insert("lookat".into(), json!({"mode": "constant", "value": "ball"}));
    assert!(again(&odd).source.contains(":lookat (keep-observed)"));
}

#[test]
fn controls_of_the_project_come_back() {
    let (i, live) = round(
        "(module t)\n(defpatch main []\n (component [speed (slider 0.5 0.0 2.0)] (let [a (td/constantCHOP :id \"a\")] (outputs :a a))))",
    );
    whole(&i, &live);
    assert!(i.source.contains("(component [speed (slider 0.5 0.0 2.0)]"), "{}", i.source);
}

#[test]
fn code_in_a_component_keeps_its_connector() {
    // The expression itself is kept as it stands, so nothing in the source reads `a`. The connector that serves it must stay all the same.
    let body = r#"(let [a (td/constantCHOP :id "a") b (td/constantCHOP :id "b")
        box (component [speed (slider 0.5 0.0 2.0)]
              (let [k (td/constantCHOP :id "k" :const0value (td-expr F32 :reads {:a (ref a)} :body (* speed (channel :a 0)))) m (td/nullCHOP :id "m" :inputs [b])] {:k k :m m}))]
    (outputs :k (get box :k) :m (get box :m)))"#;
    let (i, live) = round(&program(body));
    whole(&i, &live);
    assert!(i.source.contains(":const0value (keep-observed)") && i.source.contains(":inputs [a b]"), "{}", i.source);
    // One connector serves every reader, so naming a source twice is a mistake, and so is a place without a source.
    let bad = |x: &str| code(native_with(&i.source.replace(":inputs [a b]", x), Level::References, &[], BTreeMap::new()));
    assert_eq!((bad(":inputs [a a]"), bad(":inputs [a (none)]"), bad(":inputs []")), ("E202".into(), "E211".into(), "E211".into()));
}

#[test]
fn what_a_program_cannot_say_stays_in_the_overlay() {
    let (_, live) = round(&program(BOX));
    let mut hand = live.clone();
    // A person gave the In operator a name of its own, which no program can.
    for o in &mut hand.objects {
        o.logical_id = None;
        o.owner = None;
        if o.name == "box/in_b" {
            o.name = "box/hand".into();
        }
        for w in o.inputs.iter_mut().filter(|w| w["src"] == "box/in_b") {
            w["src"] = json!("box/hand");
        }
    }
    let i = again(&hand);
    assert!(!i.source.contains("(component"), "{}", i.source);
    assert!(i.report.iter().any(|l| l.starts_with("box: its network is not taken apart, because")), "{:#?}", i.report);
    for o in hand.objects.iter().filter(|o| o.name.starts_with("box/")) {
        assert!(i.report.iter().any(|l| l.starts_with(&format!("{}: ", o.name)) && l.ends_with("stays in the overlay")), "{}", o.name);
    }
    // What a person did to an operator that the compiler makes itself is said, because no form of the source holds it.
    let mut touched = live.clone();
    touched.objects.iter_mut().find(|o| o.name == "box/in_b").unwrap().flags.insert("bypass".into(), true);
    let i = again(&touched);
    assert!(i.source.contains("(component :id \"box\""), "{}", i.source);
    assert!(i.report.iter().any(|l| l.starts_with("box/in_b: ") && l.contains("`:bypass true`")), "{:#?}", i.report);
    // An operator that cannot be written leaves the rest of its component alone.
    let mut odd = live;
    odd.objects.push(tdl::snapshot::Object {
        name: "box/plugin".into(),
        class: "strangeCHOP".into(),
        handle: Some("x".into()),
        ..Default::default()
    });
    let i = again(&odd);
    assert!(i.source.contains("(component :id \"box\""), "{}", i.source);
    // Nobody but a person can have made it, so it is no loss that the source leaves it out.
    assert!(i.report.iter().any(|l| l.starts_with("box/plugin: not managed")), "{:#?}", i.report);
    let ours = odd.objects.iter().find(|o| o.name == "box/x").unwrap().clone();
    let plugin = odd.objects.last_mut().unwrap();
    (plugin.logical_id, plugin.owner) = (Some("main/box/@/plugin".into()), ours.owner);
    let i = again(&odd);
    assert!(i.report.iter().any(|l| l.starts_with("box/plugin: class strangeCHOP")), "{:#?}", i.report);
}

#[test]
fn a_component_that_needs_and_feeds_its_neighbour_twice_is_not_torn() {
    // By hand one can wire a -> box/x -> b -> box/y, which no nested program says.
    let body = r#"(let [a (td/constantCHOP :id "a") b (td/nullCHOP :id "b" :inputs [a])
        box (component (let [x (td/nullCHOP :id "x" :inputs [a]) y (td/nullCHOP :id "y" :inputs [b])] {:x x :y y}))
        c (td/nullCHOP :id "c" :inputs [(get box :x)]) d (td/nullCHOP :id "d" :inputs [(get box :y)])]
    (outputs :c c :d d))"#;
    let mut live = World::new(&at(&program(body), OptLevel::O0)).live;
    let from = |s: &Snapshot, n: &str| s.object(n).unwrap().inputs[0].clone();
    let x = from(&live, "c");
    live.objects.iter_mut().find(|o| o.name == "b").unwrap().inputs[0] = x;
    let i = again(&live);
    assert!(i.report.iter().any(|l| l.starts_with("box: ") && l.contains("need each other")), "{:#?}", i.report);
}

// ---------------------------------------------------------------- connectors

fn wires(w: &mut World, id: &str) -> Vec<String> {
    w.object(id).inputs.iter().map(|x| format!("{}:{}", x["src"].as_str().unwrap_or("-"), x["out"])).collect()
}

#[test]
fn a_new_reader_does_not_move_the_connectors_of_others() {
    let text = |inner: &str, order: &str| {
        program(&format!(
            "(let [a (td/constantCHOP :id \"a\") b (td/constantCHOP :id \"b\") box (component (let [{inner} x (td/nullCHOP :id \"x\" :inputs [b])] {{:x x}})) y (get box :x) out (td/nullCHOP :id \"out\" :inputs [{order}])] (outputs :o out))"
        ))
    };
    let mut w = World::new(&at(&text("", "y"), OptLevel::O0));
    let p = ok(w.sync(&at(&text("n (td/nullCHOP :id \"n\" :inputs [a])", "y"), OptLevel::O0), &Decisions::new()));
    // Without a memory of the order, `a` would be first and the wire of `b` would move.
    assert_eq!(wires(&mut w, "main/box/@"), ["b:0", "a:0"]);
    let set: Vec<_> = p.operations.iter().filter_map(Operation::change).map(|c| c.0).collect();
    assert_eq!(set, ["in.1"], "{:#?}", p.operations);
    // An order that the program writes counts.
    let own = text("n (td/nullCHOP :id \"n\" :inputs [a])", "y").replace("(component ", "(component :inputs [a b] ");
    let mut w2 = World::new(&at(&own, OptLevel::O0));
    assert_eq!(wires(&mut w2, "main/box/@"), ["a:0", "b:0"]);
}

#[test]
fn values_named_like_a_border_are_values() {
    // `out` and `in` are common names. The operators that compute them belong to the compiler as well, but they are no connectors.
    let text = |k: &str| {
        format!(
            "(module t)\n(defpatch main [[x (Signal F32)]]\n (let [a (component (let [out (* x {k}) in (+ (* x 5.0) out)] {{:out out :v (+ in 1.0)}}))] (outputs :a (get a :out) :v (get a :v))))"
        )
    };
    for level in [OptLevel::O0, OptLevel::O1] {
        let g = at(&text("2.0"), level);
        let mut w = World::new(&g);
        let numbers = |g: &Graph| {
            let all = g.nodes.iter().flat_map(|n| n.params.iter().map(move |(k, d)| ((n.id.clone(), k.clone()), d.logical())));
            all.filter(|x| !g.edges.contains(&x.0.0)).collect::<BTreeMap<_, _>>()
        };
        for ((id, k), v) in numbers(&g) {
            assert_eq!(w.object(&id).params.get(&k), v.as_ref(), "{id}.{k}");
        }
        assert!(numbers(&g).values().flatten().any(|v| v["value"].as_f64() == Some(2.0)));
        ok(w.sync(&at(&text("3.0"), level), &Decisions::new()));
        assert!(w.live.objects.iter().any(|o| o.params.values().any(|v| v["value"].as_f64() == Some(3.0))), "{level:?}");
        assert!(!g.edges.is_empty() && !["main/a/@/out", "main/a/@/in"].iter().any(|v| g.edges.contains(*v)), "{:?}", g.edges);
    }
}

#[test]
fn wires_that_a_person_swapped_are_not_swapped_back_unasked() {
    let text = |more: &str| {
        program(&format!(
            "(let [a (td/constantCHOP :id \"a\") b (td/constantCHOP :id \"b\") c (td/constantCHOP :id \"c\") box (component (let [x (td/nullCHOP :id \"x\" :inputs [a]) y (td/nullCHOP :id \"y\" :inputs [b]) {more}] {{:x x :y y}})) m (td/mathCHOP :id \"m\" :inputs [(get box :x) (get box :y)])] (outputs :m m :c c))"
        ))
    };
    let mut w = World::new(&at(&text(""), OptLevel::O0));
    w.object("main/box/@").inputs.reverse();
    let g = at(&text(""), OptLevel::O0);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    assert_eq!(wires(&mut w, "main/box/@"), ["b:0", "a:0"]);
    let next = at(&text("z (td/nullCHOP :id \"z\" :inputs [c])"), OptLevel::O0);
    let m = w.merge(&next, &Decisions::new());
    assert_eq!(m.conflicts.iter().map(|c| c.address()).collect::<Vec<_>>(), ["main/box/@#inputs"], "{:#?}", m.conflicts);
    // The answer counts, and the wires of the person stay until then.
    let keep: Decisions = [("main/box/@#inputs".to_string(), tdl::sync::Choice::Source)].into();
    ok(w.sync(&next, &keep));
    assert_eq!(wires(&mut w, "main/box/@"), ["a:0", "b:0", "c:0"]);
}

// ---------------------------------------------------------------- names, places, removal

const NAMED: &str = r#"(let [s (td/constantCHOP :id "s")
        box (component [speed (slider 0.5 0.0 2.0)]
              (let [k (td/constantCHOP :id "k" :const0value speed) m (td/mathCHOP :id "m" :inputs [k s] :gain GAIN) MORE] {:m m}))
        r (td/constantCHOP :id "r" :const0value (td-expr F32 :reads {:m (ref (get box :m))} :body (channel :m 0)))
        out (td/nullCHOP :id "out" :inputs [(get box :m)])]
    (outputs :o out :r r))"#;

/// A person renames a component; the host updates paths in code or not.
fn renamed(follow: bool) -> World {
    let g = at(&program(&NAMED.replace("GAIN", "2.0").replace("MORE", "")), OptLevel::O0);
    let mut w = World::new(&g);
    for o in &mut w.live.objects {
        if o.name == "box" || o.name.starts_with("box/") {
            o.name = o.name.replacen("box", "deck", 1);
        }
        for i in o.inputs.iter_mut().filter(|i| i.is_object()) {
            let s = i["src"].as_str().unwrap().to_string();
            if s == "box" || s.starts_with("box/") {
                i["src"] = json!(s.replacen("box", "deck", 1));
            }
        }
        for v in o.params.values_mut().filter(|v| follow && v["mode"] == "expression") {
            v["expr"] = json!(v["expr"].as_str().unwrap().replace("'../box'", "'../deck'").replace("'box/", "'deck/"));
        }
    }
    w
}

#[test]
fn a_component_renamed_by_hand_keeps_everything_in_it() {
    for follow in [true, false] {
        let mut w = renamed(follow);
        let g = at(&program(&NAMED.replace("GAIN", "2.0").replace("MORE", "")), OptLevel::O0);
        let m = w.merge(&g, &Decisions::new());
        assert!(m.conflicts.is_empty(), "{:#?}", m.conflicts);
        // Only the new name of the component itself is an edit.
        assert_eq!(m.overrides.fields.iter().map(|(id, f)| (id.as_str(), f.len())).collect::<Vec<_>>(), [("main/box/@", 1)], "{follow}");
        let p = ok(w.sync(&g, &Decisions::new()));
        assert!(
            p.operations.iter().all(|o| matches!(o, Operation::SetParam { .. })) && p.operations.is_empty() == follow,
            "{:#?}",
            p.operations
        );
        // Later changes of the program reach the renamed component, new operators as well.
        let next = at(&program(&NAMED.replace("GAIN", "3.0").replace("MORE", "z (td/nullCHOP :id \"z\" :inputs [m])")), OptLevel::O0);
        let p = ok(w.sync(&next, &Decisions::new()));
        assert_eq!(p.changes()["delete"], 0);
        // An edit of code that names the component is an edit, not a conflict.
        let mut edited = World { live: w.live.clone(), base: w.base.clone(), handles: w.handles, factory: false };
        let own = json!({"mode": "expression", "expr": "op('../deck').par.Speed * 2"});
        edited.object("main/box/@/k").params.insert("const0value".into(), own.clone());
        let m = edited.merge(&next, &Decisions::new());
        assert!(m.conflicts.is_empty(), "{:#?}", m.conflicts);
        assert_eq!(m.overrides.get("main/box/@/k", "par.const0value").map(|o| o.value.clone()), Some(own));
        assert_eq!(w.object("main/box/@/z").name, "deck/z");
        assert_eq!(w.value("main/box/@/m", "gain"), 3.0);
        assert_eq!(w.object("main/box/@/k").params["const0value"]["expr"], "parent().par.Speed");
        // Removing it from the program removes all of it, although every name in it is another one now.
        let none = at(&program("(let [s (td/constantCHOP :id \"s\")] (outputs :s s))"), OptLevel::O0);
        ok(w.sync(&none, &Decisions::new()));
        assert_eq!(w.live.objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["s"]);
    }
}

#[test]
fn an_operator_in_another_component_is_a_new_one_and_the_plan_says_so() {
    let (inside, outside) = (
        "(let [box (component (let [k (td/constantCHOP :id \"k\") m (td/nullCHOP :id \"m\" :inputs [k])] {:m m}))] (outputs :m (get box :m)))",
        "(let [k (td/constantCHOP :id \"k\") box (component (let [m (td/nullCHOP :id \"m\" :inputs [k])] {:m m}))] (outputs :m (get box :m)))",
    );
    let mut w = World::new(&at(&program(inside), OptLevel::O0));
    let before = w.object("main/box/@").handle.clone();
    let p = ok(w.sync(&at(&program(outside), OptLevel::O0), &Decisions::new()));
    assert!(p.notes.iter().any(|n| n.starts_with("main/box/@/k is made again as main/k")), "{:#?}", p.notes);
    assert!(p.approvals_required.contains("delete:main/box/@/k"));
    // What did not move is the same operator as before.
    assert_eq!(w.object("main/box/@").handle, before);
}

#[test]
fn a_component_keeps_its_id_under_another_let_name() {
    let text = |n: &str| program(&format!("(let [{n} (component :id \"box\" (td/constantCHOP :id \"k\"))] (outputs :k {n}))"));
    let mut w = World::new(&at(&text("box"), OptLevel::O0));
    assert!(ok(w.sync(&at(&text("deck"), OptLevel::O0), &Decisions::new())).operations.is_empty());
}

#[test]
fn a_stopped_request_goes_on_only_with_what_it_made() {
    use tdl::sync::Base;
    let g = at(&program(&NAMED.replace("GAIN", "2.0").replace("MORE", "")), OptLevel::O0);
    let done = World::new(&g).live;
    let empty = Snapshot { objects: vec![], ..done.clone() };
    let none = BTreeSet::new();
    let p = ok(build(&Request { graph: &g, live: &empty, target: target(), deletes: &none, approvals: &none }));
    let made: BTreeMap<String, String> = done.objects.iter().map(|o| (o.logical_id.clone().unwrap(), o.handle.clone().unwrap())).collect();
    let resume =
        |live: &Snapshot, made: &BTreeMap<String, String>| Base::resume(None, (&g, &Default::default()), &p.result, made, live, target());
    // Everything exists, but one wire and one value did not get there, and a person changed another value.
    let mut live = done.clone();
    let m = live.objects.iter_mut().find(|o| o.name == "box/m").unwrap();
    m.inputs.clear();
    m.params.clear();
    live.objects.iter_mut().find(|o| o.name == "s").unwrap().params.insert("const0value".into(), json!({"mode": "constant", "value": 9.0}));
    let b = resume(&live, &made).unwrap();
    let merged = ok(tdl::sync::merge(&b, &g, &live, &Decisions::new(), target()));
    assert!(merged.conflicts.is_empty() && merged.deletes.is_empty(), "{:#?}", merged.conflicts);
    let p2 = ok(build(&Request { graph: &merged.graph, live: &live, target: target(), deletes: &none, approvals: &none }));
    assert!(!p2.operations.is_empty() && p2.operations.iter().all(|o| o.id() == "main/box/@/m"), "{:#?}", p2.operations);
    // An operator that is not the one from the receipt stays unknown, whatever marks it carries.
    let mut other = live.clone();
    other.objects.iter_mut().find(|o| o.name == "box/k").unwrap().handle = Some("another".into());
    let b = resume(&other, &made).unwrap();
    let c = ok(tdl::sync::merge(&b, &g, &other, &Decisions::new(), target())).conflicts;
    assert_eq!(c.iter().map(|c| (c.code.as_str(), c.id.as_str())).collect::<Vec<_>>(), [("E712", "main/box/@/k")]);
    assert!(resume(&live, &BTreeMap::new()).is_none());
}

// ---------------------------------------------------------------- where it comes from

#[test]
fn every_operator_in_a_component_knows_its_source() {
    let text = program(BOX);
    let n = ok(native_with(&text, Level::References, &[], BTreeMap::new()));
    for node in &n.graph.nodes {
        let o = n.origins.find(&node.id, None);
        assert!(!o.is_empty() && !o[0].spans.is_empty(), "{}", node.id);
        if border(&node.id).is_none() && !node.id.ends_with("/@") {
            let s = &o[0].spans[0];
            assert!(text[s.start..s.end].contains(&node.class), "{}: {}", node.id, &text[s.start..s.end]);
        }
    }
    // A value changed by hand goes back into the literal, also deep inside and on the component itself.
    let text = program(&STAGE.replace(":tz 5.0", ":tz 5.5"));
    let build = |t: &str| native_with(t, Level::References, &[], BTreeMap::new());
    let now = ok(build(&text));
    for (id, field, v, want) in [("main/stage/@/cam", "par.tz", json!(7.25), ":tz 7.25"), ("main/stage/@", "par.w", json!(800), ":w 800")] {
        let value = json!({"mode": "constant", "value": v});
        let e = ok(tdl::writeback::write_back(&now, id, field, &value, |_| Ok(text.clone()), |_, t| build(t)));
        assert!(e.text.contains(want), "{}", e.text);
    }
}

// ---------------------------------------------------------------- documents

#[test]
fn a_document_holds_components_and_gives_them_back() {
    let g = at(&program(BOX), OptLevel::O0);
    let s = ok(tdxn::snapshot_of(&g));
    let d = ok(tdxn::export(&s, "test", Some(target())));
    ok(tdxn::check(&d, target()));
    let top: Vec<&str> = d["operators"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(top, ["box", "a", "b", "out"]);
    let back = ok(tdxn::read(&ok(tdxn::parse(&tdxn::yaml(&d))), "main", target()));
    assert_eq!(difference(&g, &back), []);
    assert_eq!(ok(tdxn::export(&back, "test", Some(target()))), d);
    let i = again(&back);
    assert!(i.source.contains("(component :id \"box\"") && i.source.contains("(component :id \"inner\""), "{}", i.source);
    // References go from where they stand.
    let scene = r#"(let [cam (td/cameraCOMP :id "cam") box (component (let [geo (component :class geometryCOMP (td/sphereSOP :id "s")) r (td/renderTOP :id "r" :geometry (ref geo) :camera (ref cam))] {:r r}))] (outputs :r (get box :r)))"#;
    let g = at(&program(scene), OptLevel::O0);
    let d = ok(tdxn::export(&ok(tdxn::snapshot_of(&g)), "test", Some(target())));
    let r =
        d.pointer("/operators").unwrap().as_array().unwrap().iter().find(|o| o["name"] == "box").unwrap()["children"].as_array().unwrap();
    let r = &r.iter().find(|o| o["name"] == "r").unwrap()["parameters"];
    assert_eq!((&r["geometry"], &r["camera"]), (&json!("geo"), &json!("../cam")));
    let back = ok(tdxn::read(&d, "main", target()));
    assert_eq!(difference(&g, &back), []);
    again(&back);
}

#[test]
fn a_document_says_what_it_cannot_hold() {
    let refused =
        |body: &str| *tdxn::export(&ok(tdxn::snapshot_of(&at(&program(body), OptLevel::O0))), "test", Some(target())).unwrap_err();
    let one = |options: &str| format!("(let [box (component {options} {{:k (td/constantCHOP :id \"k\")}})] (outputs :k (get box :k)))");
    for (options, text) in
        [("[a (toggle true)]", "controls"), (":flags {:viewer true}", ":flags"), (":class geometryCOMP :initial :empty", ":initial")]
    {
        let d = refused(&one(options));
        assert!(d.code == "E460" && d.message.contains(text), "{options}: {d:?}");
    }
    // The older call knows no catalog and cannot tell a path from a text.
    let s = ok(tdxn::snapshot_of(&at(&program(&one("")), OptLevel::O0)));
    assert_eq!(code(tdxn::document(&s, "test")), "E460");
    let mut lost = s;
    lost.objects.retain(|o| o.name != "box");
    assert_eq!(code(tdxn::export(&lost, "test", Some(target()))), "E460");
}

// ---------------------------------------------------------------- random programs

/// Shape of one network: operators that read earlier ones, and components. Numbers choose among what is visible.
#[derive(Clone, Debug)]
enum Item {
    Op { reads: Vec<usize>, extra: u8 },
    Box { items: Vec<Item>, gives: Vec<usize>, extra: u8 },
}

fn items(depth: u32) -> BoxedStrategy<Vec<Item>> {
    let op = (prop::collection::vec(0usize..40, 0..3), 0u8..12).prop_map(|(reads, extra)| Item::Op { reads, extra });
    if depth == 0 {
        return prop::collection::vec(op, 0..4).boxed();
    }
    let boxes = (items(depth - 1), prop::collection::vec(0usize..8, 0..3), 0u8..12).prop_map(|(items, gives, extra)| Item::Box {
        items,
        gives,
        extra,
    });
    prop::collection::vec(prop_oneof![3 => op, 1 => boxes], 0..6).boxed()
}

/// Writes the items. `seen` holds how the operators around can be named here. Returns bindings and what is new.
fn write(items: &[Item], seen: &[String], prefix: &str) -> (String, Vec<(String, String)>) {
    let mut seen = seen.to_vec();
    let (mut text, mut made) = (String::new(), vec![]);
    for (i, x) in items.iter().enumerate() {
        // The same operator names appear in many components.
        let (name, local) = (format!("n{i}"), format!("v{prefix}-{i}"));
        match x {
            Item::Op { reads, extra } => {
                let from: Vec<&str> = reads.iter().filter(|_| !seen.is_empty()).map(|r| seen[r % seen.len()].as_str()).collect();
                let first = from.first().copied();
                let more = match (extra, first) {
                    (0, _) => " :gain 0.25 :flags {:bypass true}".into(),
                    (1, _) => " :flags {:lock true :viewer true}".into(),
                    (2, Some(f)) => format!(" :exporttable (keep-observed) :gain (channel {f} 0)"),
                    (3, Some(f)) => format!(" :postoff (td-expr F32 :reads {{:x (ref {f})}} :body (* 2.0 (channel :x 0)))"),
                    (4, _) => " :chopop \"add\" :gain 0.1".into(),
                    _ => String::new(),
                };
                let more = more.replace(" :exporttable (keep-observed)", "");
                text += &match from.is_empty() {
                    true => format!(" {local} (td/constantCHOP :id \"{name}\" :const0value {i}.5)"),
                    false => format!(" {local} (td/mathCHOP :id \"{name}\" :inputs [{}]{more})", from.join(" ")),
                };
                seen.push(local.clone());
                made.push((name, local));
            }
            Item::Box { items, gives, extra } => {
                let (inner, own) = write(items, &seen, &format!("{prefix}-{i}"));
                if own.is_empty() {
                    continue;
                }
                let out: BTreeMap<&str, &str> = gives.iter().map(|g| &own[g % own.len()]).map(|o| (o.0.as_str(), o.1.as_str())).collect();
                let options = match extra {
                    0 => ":class geometryCOMP :tx 1.5 :initial :empty",
                    1 => ":flags {:allow-cooking false}",
                    2 => "[a-b (slider 0.5 0.0 1.0) n1 (toggle true :label \"First\")]",
                    3 => ":class containerCOMP :w 320 [:header \"Top\" size (slider 1 0 4)]",
                    _ => "",
                };
                let record: Vec<String> = out.iter().map(|(k, v)| format!(":{} {v}", k.replace('/', "-"))).collect();
                text += &format!(" {local} (component :id \"{name}\" {options} (let [{inner}] {{{}}}))", record.join(" "));
                for k in out.keys() {
                    seen.push(format!("(get {local} :{})", k.replace('/', "-")));
                    made.push((format!("{name}/{k}"), seen.last().unwrap().clone()));
                }
            }
        }
    }
    (text, made)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever components a program makes, the network comes back as the same components with the same identities, at both levels and
    /// through a document.
    #[test]
    fn random_components_import_without_changes(all in items(2)) {
        let (text, made) = write(&all, &[], "");
        prop_assume!(!made.is_empty());
        let out: Vec<String> = made.iter().enumerate().map(|(i, m)| format!(":o{i} {}", m.1)).collect();
        let text = program(&format!("(let [{text}] (outputs {}))", out.join(" ")));
        let g = at(&text, OptLevel::O0);
        let w = World::new(&g);
        let i = again(&w.live);
        whole(&i, &w.live);
        if let Ok(d) = tdxn::export(&w.live, "t", Some(target())) {
            ok(tdxn::check(&d, target()));
            let back = ok(tdxn::read(&d, "main", target()));
            prop_assert_eq!(difference(&g, &back), vec![]);
            again(&back);
        }
        for n in g.nodes.iter().filter(|n| n.params.contains_key(CONTROLS)) {
            let text = matches!(&n.params[CONTROLS], Driver::Constant { value: Value::String(_) });
            prop_assert!(text);
        }
    }
}
