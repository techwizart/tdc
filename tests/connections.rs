//! Wires of every kind: second outputs, connectors of components that nobody described, long and sparse lists of inputs, loops that wait a frame,
//! and the wires between components from top to bottom.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::graph::Graph;
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::snapshot::{Object, Snapshot};

fn at(body: &str, level: OptLevel) -> tdl::diag::Res<Graph> {
    let text = format!("(module t)\n(defpatch main []\n  {body})");
    native_at(&text, Level::Open, &Options { level, ..Options::default() }).map(|n| n.graph)
}

/// Sends a program to the model and imports it. Both levels of the optimizer make the same of both sources.
#[track_caller]
fn round(body: &str) -> (Graph, Snapshot, String) {
    let g = ok(at(body, OptLevel::O0));
    assert_eq!(network(&g), network(&ok(at(body, OptLevel::O1))), "the optimizer leaves it alone");
    let w = World::new(&g);
    let i = ok(tdl::import::import_for(&w.live, "imported", "main", target(), Level::Open, &Default::default()));
    for level in [OptLevel::O0, OptLevel::O1] {
        let policy = Options { level, ..Options::default() };
        let back = ok(native_at(&i.source, Level::Open, &policy).map_err(|mut d| {
            d.message += &format!("\n{}", i.source);
            d
        }));
        assert_eq!(network(&back.graph), network(&g), "{}\n{:#?}", i.source, i.report);
    }
    (g, w.live, i.source)
}

#[test]
fn an_output_above_the_first_needs_no_proof() {
    let body = r#"(let [many (td/audiodeviceinCHOP :id "many")
        last (td/mergeCHOP :id "last" :inputs [(port many 3) many (port many 1)])] (outputs :v last :w (port many 2)))"#;
    let (g, ..) = round(body);
    assert_eq!(named(&g, "last").inputs.iter().flatten().map(|w| w.out).collect::<Vec<_>>(), [3, 0, 1]);
    assert_eq!(code(at(r#"(outputs :v (port (td/waveCHOP :id "n") -1))"#, OptLevel::O0)), "E320");
}

#[test]
fn what_a_component_gives_is_not_judged_by_its_own_family() {
    // Nobody described what stands in these two, and their connectors may carry anything.
    let body = r#"(let [box (td/containerCOMP :id "box")
        a (td/nullTOP :id "a" :inputs [box])
        b (td/nullCHOP :id "b" :inputs [(port box 1)])
        c (td/nullTOP :id "c" :inputs [(external "theirs" td/baseCOMP)])
        d (td/nullTOP :id "d" :inputs [(external "other" COMP)])
        home (component (td/levelTOP :id "deep" :inputs [(port box 2)]))]
    (outputs :a a :b b :c c :d d :home home))"#;
    let g = ok(at(body, OptLevel::O0));
    assert_eq!(named(&g, "b").inputs[0].as_ref().map(|w| (w.src.as_str(), w.out)), Some(("main/box", 1)));
    // Through the border goes what the reader takes.
    assert!(g.nodes.iter().any(|n| n.name.starts_with("home/") && n.class == "inTOP"), "{:?}", g.nodes);
    // The same without the wire from an operator outside, which the model of the host does not have.
    round(
        r#"(let [box (td/containerCOMP :id "box") a (td/nullTOP :id "a" :inputs [box]) b (td/nullCHOP :id "b" :inputs [(port box 1)])] (outputs :a a :b b))"#,
    );
    // Neither does its class say how many connectors a component of the program has, and for what.
    round(
        r#"(let [a (td/constantTOP :id "a") b (td/constantTOP :id "b") w (component :class windowCOMP :inputs [b a] (td/crossTOP :id "x" :inputs [a b]))] (outputs :w w))"#,
    );
    let d = at(r#"(let [box (td/containerCOMP :id "box") home (component :inputs [(port box 1)] {:x (td/waveCHOP :id "x")})] (outputs :x (get home :x)))"#, OptLevel::O0)
        .unwrap_err();
    assert!(d.code == "E460" && d.message.contains("output 1"), "{d}");
}

#[test]
fn long_and_sparse_lists_of_inputs() {
    let long =
        r#"(let [xs (for [i (range 600) :key i] (td/constantCHOP :id (str "c" i)))] (outputs :v (td/mergeCHOP :id "m" :inputs xs)))"#;
    let (g, ..) = round(long);
    assert_eq!(named(&g, "m").inputs.len(), 600);
    let sparse = r#"(let [a (td/constantCHOP :id "a") m (td/switchCHOP :id "m" :inputs [(none) a (none) (none) a])] (outputs :v m))"#;
    let (g, _, source) = round(sparse);
    assert_eq!(named(&g, "m").inputs.iter().map(Option::is_some).collect::<Vec<_>>(), [false, true, false, false, true]);
    assert!(source.contains(":inputs [(none) a (none) (none) a]"), "{source}");
    // A missing source is found in every place.
    let mut g = ok(at(long, OptLevel::O0));
    let m = g.nodes.iter_mut().find(|n| n.name == "m").unwrap();
    m.inputs[500].as_mut().unwrap().src = "main/nothing".into();
    let d = g.check(target()).unwrap_err();
    assert!(d.message.contains("[500]") && d.message.contains("missing operator"), "{d}");
}

#[test]
fn loops_through_operators_that_wait_a_frame() {
    // A loop of wires, and one through a reference. Neither class has an adapter.
    let wires = r#"(let [start (td/constantCHOP :id "start")
        loop (rec [[fb CHOP] (td/feedbackCHOP :id "fb" :inputs [sum]) [sum CHOP] (td/mathCHOP :id "sum" :inputs [start fb])] {:sum sum})]
      (outputs :v (get loop :sum)))"#;
    let (_, _, source) = round(wires);
    assert!(source.contains("(rec [[") && source.contains(":inputs [sum]"), "{source}");
    let named_loop = r#"(let [start (td/gridPOP :id "start")
        loop (rec [[fb POP] (td/feedbackPOP :id "fb" :inputs [start] :targetpop (ref end)) [end POP] (td/nullPOP :id "end" :inputs [fb])] {:end end})]
      (outputs :v (get loop :end)))"#;
    let (_, _, source) = round(named_loop);
    assert!(source.contains(":targetpop (ref end)"), "{source}");
    // Every other loop is still an error.
    let other =
        r#"(outputs :v (get (rec [[a CHOP] (td/nullCHOP :id "a" :inputs [b]) [b CHOP] (td/nullCHOP :id "b" :inputs [a])] {:b b}) :b))"#;
    assert_eq!(code(at(other, OptLevel::O0)), "E410");
    // The simulator says that it does not know, whatever comes first.
    let p = ok(compile(&format!("(module t)\n(defpatch main []\n  {wires})")));
    let f = ok(ok(tdl::sim::Sim::new(&p, target())).step(&BTreeMap::new(), None, 1.0 / 60.0));
    assert_eq!(f.unsupported.len(), 1, "{f:?}");
}

/// Loops that TouchDesigner documents, and how they are written without hiding anything.
const PARTICLES: &str = r#"(let [start (td/pointgeneratorPOP :id "start")
      loop (rec [[parts POP] (td/particlePOP :id "parts" :inputs [start] :targetpop (ref end))
                 [push POP] (td/forceradialPOP :id "push" :inputs [parts])
                 [end POP] (td/nullPOP :id "end" :inputs [push])] {:end end})]
  (outputs :v (get loop :end)))"#;
const SOLVED: &str = r#"(let [goal (td/nullCOMP :id "goal" :tx 2.0)
      arm (rec [[hip td/boneCOMP] (td/boneCOMP :id "hip" :length 2.0 :rx (channel ik "hip:rx") :ry (channel ik "hip:ry"))
                [knee td/boneCOMP] (td/boneCOMP :id "knee" :length 2.0 :under (ref hip) :rx (channel ik "knee:rx"))
                [ik CHOP] (td/inversekinCHOP :id "ik" :solvertype "inverse" :boneroot (ref hip) :boneend (ref knee) :endaffector (ref goal))] {:ik ik})]
  (outputs :v (get arm :ik)))"#;
const SHOWS: &str = r#"(let [all (rec [[box td/containerCOMP] (td/containerCOMP :id "box" :top (ref img))
                 [mouse CHOP] (td/panelCHOP :id "mouse" :component (ref box))
                 [img TOP] (td/constantTOP :id "img" :colorr (channel mouse 0))] {:img img})]
  (outputs :v (get all :img)))"#;
const EACH_OTHER: &str = r#"(let [both (rec [[a COMP] (td/geometryCOMP :id "a" :tx (td-expr F32 :reads {:b (ref b)} :body (+ (param :b :ty) 1.0)) :tz 3.0)
                  [b COMP] (td/geometryCOMP :id "b" :tx (td-expr F32 :reads {:a (ref a)} :body (param :a :tz)) :ty (bind (param (ref a) :ry)))] {:a a :b b})]
  (outputs :a (get both :a) :b (get both :b)))"#;
const PHYSICS: &str = r#"(let [all (rec [[world td/bulletsolverCOMP] (td/bulletsolverCOMP :id "world" :feedback (ref pushed))
                 [found CHOP] (td/bulletsolverCHOP :id "found" :comp (ref world))
                 [pushed CHOP] (td/mathCHOP :id "pushed" :inputs [found])] {:p pushed})]
  (outputs :v (get all :p)))"#;

fn told(body: &str) -> Vec<tdl::diag::Diagnostic> {
    let text = format!("(module t)\n(defpatch main []\n  {body})");
    let n = ok(native_at(&text, Level::Open, &Options { level: OptLevel::O0, ..Options::default() }));
    let open = n.logical.certificate.unresolved.iter().filter(|u| u.contains("need each other")).count();
    let said: Vec<_> = n.logical.warnings.into_iter().filter(|w| w.message.contains("need each other")).collect();
    assert_eq!(open, said.len(), "what a warning says is unresolved as well");
    said
}

#[test]
fn documented_loops_need_nothing_opaque() {
    for body in [PARTICLES, SOLVED, SHOWS, EACH_OTHER, PHYSICS] {
        let (g, _, source) = round(body);
        assert!(!source.contains("opaque") && !source.contains("keep-observed"), "{source}");
        assert!(ok(at(&source_body(&source), OptLevel::O0)).check(target()).is_ok(), "{:?}", g.nodes);
    }
    // A delay is a fact of the contracts. Where only the parameters are free of a circle, that is said, and strict mode refuses it.
    assert_eq!([PARTICLES, PHYSICS].map(|b| told(b).len()), [0, 0]);
    for (body, names, source) in [
        (SOLVED, "main/hip, main/knee, main/ik", Some("Inverse Kin")),
        (SHOWS, "main/box, main/mouse, main/img", Some("Panel Value")),
        (EACH_OTHER, "main/a, main/b", None),
    ] {
        let w = told(body);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].code == "W312" && w[0].message.starts_with(names) && w[0].message.contains("not confirmed"), "{w:?}");
        assert_eq!(w[0].contract.as_ref().map(|c| source.is_some_and(|s| c.contains(s))), source.map(|_| true), "{w:?}");
        let text = format!("(module t)\n(defpatch main []\n  {body})");
        let job = tdl::compiler::Job {
            file: "t.tdl",
            text: &text,
            sources: &BTreeMap::new(),
            patch: "main",
            target: target(),
            budget: Default::default(),
            strict: true,
        };
        assert_eq!(job.logical().err().map(|d| d.code), Some("W312".into()));
    }
}

#[test]
fn the_cook_model_claims_nothing_about_an_unconfirmed_loop() {
    let cook = ok(tdl::cook::contract::Contracts::parse(&read("schemas/cook/offline.json")));
    let loops = |body: &str| {
        let r = tdl::cook::network::Reading {
            contracts: &cook,
            trust: tdl::cook::contract::Level::Inferred,
            assume: &Default::default(),
            flags: &Default::default(),
            inputs: &Default::default(),
            cooking: true,
        };
        let g = ok(at(body, OptLevel::O0)).direct(target());
        let n = tdl::cook::network::Network::build(&g, &r);
        n.cycles.iter().map(Vec::len).collect::<Vec<_>>()
    };
    // Per operator there is a loop, and it says so instead of an order.
    assert_eq!([SOLVED, SHOWS, EACH_OTHER].map(loops), [vec![3], vec![3], vec![2]]);
}

/// The body of the patch in a source text.
fn source_body(source: &str) -> String {
    let i = source.find("(defpatch main []").unwrap() + "(defpatch main []".len();
    source[i..].trim().strip_suffix(')').unwrap().to_string()
}

#[test]
fn real_circles_stay_errors() {
    for (why, body, from, to) in [
        (
            "the solver starts from where the goal is, and the goal moves with the chain",
            SOLVED,
            r#":endaffector (ref goal)"#,
            r#":endaffector (ref knee)"#,
        ),
        ("only the rotations are written over", SOLVED, r#":length 2.0 :rx (channel ik "hip:rx")"#, r#":length (channel ik "hip:rx")"#),
        (
            "what stands above the root counts in full",
            SOLVED,
            r#"[ik CHOP]"#,
            r#"[top td/boneCOMP] (td/boneCOMP :id "top" :rx (channel ik 0)) [ik CHOP]"#,
        ),
        (
            "the size of a panel decides where the mouse is",
            SHOWS,
            ":top (ref img)",
            ":w (td-expr Int :reads {:m (ref mouse)} :body (channel :m 0))",
        ),
        ("two values that wait for each other", EACH_OTHER, "(+ (param :b :ty) 1.0)", "(+ (param :b :tx) 1.0)"),
        ("the wire beside the delayed reference", PARTICLES, ":inputs [start]", ":inputs [end]"),
        ("an operator between, which waits for nobody", PHYSICS, ":inputs [found]", ":inputs [found] :gain (channel pushed 0)"),
    ] {
        let mut text = body.replace(from, to);
        if why.starts_with("what stands above") {
            text = text.replace(r#":id "hip" :length"#, r#":id "hip" :under (ref top) :length"#);
        }
        if why.starts_with("two values") {
            text = text.replace("(param :a :tz)", "(param :a :tx)");
        }
        assert_ne!(text, body);
        let d = at(&text, OptLevel::O0).expect_err(why);
        assert!(d.code == "E410" && d.message.contains(" -> "), "{why}: {d}");
    }
    // The forum of TouchDesigner knows this one: the target of a camera hangs on the camera.
    let d = at(r#"(outputs :v (get (rec [[eye td/cameraCOMP] (td/cameraCOMP :id "eye" :lookat (ref aim)) [aim td/nullCOMP] (td/nullCOMP :id "aim" :under (ref eye))] {:e eye}) :e))"#, OptLevel::O0).unwrap_err();
    assert!(d.code == "E410" && d.message.contains("main/eye.lookat") && d.message.contains("main/aim.@under"), "{d}");
    // An operator may read another parameter of its own, not what it gives.
    let own = |body: &str| {
        at(
            &format!(
                r#"(outputs :v (get (rec [[x CHOP] (td/constantCHOP :id "x" :const1value 2.0 :const0value (td-expr F32 :reads {{:x (ref x)}} :body {body}))] {{:x x}}) :x))"#
            ),
            OptLevel::O0,
        )
    };
    assert!(own("(param :x :const1value)").is_ok());
    assert_eq!([own("(param :x :const0value)"), own("(channel :x 0)")].map(code), ["E410", "E410"]);
}

#[test]
fn a_direct_reference_closes_a_circle_like_any_other() {
    let circle = |how: &str| {
        let body = format!(
            r#"(let [a (rec [[a CHOP] (td/nullCHOP :id "a" :inputs [(component (td/selectCHOP :id "pick" :chops ({how} a)))])] a)] (outputs :v a))"#
        );
        code(at(&body, OptLevel::O0))
    };
    assert_eq!((circle("direct"), circle("ref")), ("E410".into(), "E410".into()));
}

/// `one` with every choice of `ref` and `direct` for its two references `HOW`, only `ref` first.
fn both_ways(one: &str) -> Vec<String> {
    let ways = [["ref", "ref"], ["ref", "direct"], ["direct", "ref"], ["direct", "direct"]];
    ways.iter().map(|w| w.iter().fold(one.to_string(), |s, how| s.replacen("HOW", how, 1))).collect()
}

/// The finished graph is checked again and would hide a gap here, so nothing is lowered.
#[test]
fn the_logical_program_depends_on_a_direct_reference_like_on_any_other() {
    let logical = |body: &str| compile(&format!("(module t)\n(defpatch main []\n  {body})"));
    let facts = |body: &str| {
        let p = ok(logical(body));
        let deps: Vec<_> = tdl::validate::dependencies(&p, target()).iter().map(|d| (d.from, d.to, d.delayed)).collect();
        let loops: Vec<String> = tdl::validate::unconfirmed_loops(&p, target()).into_iter().map(|d| d.message).collect();
        let c = ok(tdl::validate::validate(&p, target(), false));
        (deps, loops, c.ranks, c.unresolved)
    };
    // Loops that wait a frame, and those that nobody confirmed.
    for body in [PARTICLES, SOLVED, SHOWS, PHYSICS] {
        assert_eq!(facts(&body.replace("(ref ", "(direct ")), facts(body), "{body}");
    }
    assert!(facts(&PARTICLES.replace("(ref ", "(direct ")).0.iter().any(|d| d.2), "one of them waits");
    let list = r#"(let [a (td/constantCHOP :id "a") b (td/constantCHOP :id "b") s (td/selectCHOP :id "s" :chops [(HOW a) (HOW b)])] (outputs :s s))"#;
    let circle = r#"(let [k (td/constantCHOP :id "k")
        a (rec [[a CHOP] (td/nullCHOP :id "a" :inputs [s]) [s CHOP] (td/selectCHOP :id "s" :chops LIST)] a)] (outputs :a a))"#;
    let [first, more @ ..] = &both_ways(list)[..] else { unreachable!() };
    assert_eq!(facts(first).0.len(), 2);
    more.iter().for_each(|x| assert_eq!(facts(x), facts(first), "{x}"));
    let said = |body: &str| logical(body).err().map(|d| (d.code, d.message));
    for list in ["(HOW a)", "[(HOW a) (HOW k)]", "[(HOW k) (HOW a)]"] {
        let [first, more @ ..] = &both_ways(&circle.replace("LIST", list))[..] else { unreachable!() };
        assert_eq!(said(first).map(|d| d.0), Some("E410".into()));
        more.iter().for_each(|x| assert_eq!(said(x), said(first), "{x}"));
    }
    // A component as its own master.
    let own = |how: &str| said(&format!("(let [b (component :as me :clone ({how} me) (td/constantCHOP :id \"k\"))] (outputs :b b))"));
    assert_eq!((own("ref").map(|d| d.0), own("direct")), (Some("E410".into()), own("ref")));
}

#[test]
fn an_import_keeps_a_direct_reference_and_says_so() {
    let body = r#"(let [top (td/constantCHOP :id "top") score (component {:bus (td/constantCHOP :id "bus")})
        stage (component (td/selectCHOP :id "pick" :chops [(direct (get score :bus)) (direct top)]))] (outputs :v stage))"#;
    let w = World::new(&ok(at(body, OptLevel::O0)));
    let i = imported(&w.live);
    assert!(i.source.contains(":chops (keep-observed)"), "{}", i.source);
    assert!(i.report.iter().any(|r| r.contains("stage/pick.chops") && r.contains("overlay")), "{:?}", i.report);
    assert_eq!(ok(restored(&i.overlay)).objects, w.live.objects);
}

#[test]
fn a_name_in_rec_may_have_a_class() {
    let two = |a: &str| {
        at(
            &format!(
                r#"(outputs :v (get (rec [[eye {a}] (td/cameraCOMP :id "eye") [view TOP] (td/renderTOP :id "view" :camera (ref eye))] {{:v view}}) :v))"#
            ),
            OptLevel::O0,
        )
    };
    // The camera of a render has to be one, which the family does not tell.
    assert!(two("td/cameraCOMP").is_ok());
    assert_eq!(code(two("COMP")), "E210");
    let d = two("td/nullCOMP").unwrap_err();
    assert!(d.code == "E210" && d.message.contains("td/nullCOMP") && d.message.contains("td/cameraCOMP"), "{d}");
    assert_eq!([two("(Signal F32)"), two("td/nothingCOMP")].map(code), ["E210", "E210"]);
}

#[test]
fn a_parameter_is_read_where_it_is_and_only_data_goes_through_a_border() {
    let inside = |body: &str| {
        format!(
            r#"(let [far (td/lfoCHOP :id "far" :frequency 2.0) box (component {{:k (td/constantCHOP :id "k" :const0value (td-expr F32 :reads {{:l (ref far)}} :body {body}))}})] (outputs :v (get box :k)))"#
        )
    };
    let expr = |g: &Graph| named(g, "box/k").params["const0value"].logical().unwrap()["expr"].as_str().unwrap().to_string();
    let (g, ..) = round(&inside("(param :l :frequency)"));
    assert_eq!(expr(&g), "op('../far').par.frequency");
    assert!(named(&g, "box").inputs.is_empty(), "nothing flows into it");
    let (g, ..) = round(&inside("(channel :l 0)"));
    assert_eq!((expr(&g), named(&g, "box").inputs.len()), ("op('in_far')[0]".into(), 1));
    let g = ok(at(&inside("(* (channel :l 0) (param :l :frequency))"), OptLevel::O0));
    assert_eq!((expr(&g), named(&g, "box").inputs.len()), ("(op('in_far')[0] * op('../far').par.frequency)".into(), 1));
}

#[test]
fn a_depth_top_looks_at_a_render_or_a_light() {
    let on = |x: &str, name: &str| {
        let text = format!(
            "(module t)\n(defpatch main []\n (let [x (td/{x} :id \"x\") d (td/depthTOP :id \"d\" :{name} (ref x))] (outputs :v d)))"
        );
        native_at(&text, Level::Open, &Options::default())
    };
    let doubt = |x: &str| ok(on(x, "op")).logical.warnings.iter().filter(|w| w.message.contains("depthTOP.op")).count();
    // The help names the first three. The declaration speaks of any 3D object, which nobody has seen to work.
    assert_eq!(["renderTOP", "renderpassTOP", "lightCOMP", "geometryCOMP"].map(doubt), [0, 0, 0, 1]);
    assert_eq!([on("constantTOP", "op"), on("baseCOMP", "op")].map(code), ["E210", "E210"]);
    // The help calls the parameter by an older name.
    let d = on("renderTOP", "rendertop").err().unwrap();
    assert!(d.code == "E302" && d.fixes[0].replacement.as_deref() == Some(":op"), "{d:?}");
}

const BODIES: &str = r#"(let [root (td/nullCOMP :id "root")
      arm (component :class geometryCOMP :initial :empty :under (ref root) :tx 1.0
            (let [tip (td/nullCOMP :id "tip") nail (td/geometryCOMP :id "nail" :under (ref tip))] {:nail nail}))
      hand (td/cameraCOMP :id "hand" :under (ref arm))
      frame (td/containerCOMP :id "frame")
      knob (td/sliderCOMP :id "knob" :under (ref frame))
      seen (td/lightCOMP :id "seen" :under (ref (external "theirs" td/geometryCOMP)))]
  (outputs :a hand :b knob :c seen))"#;

#[test]
fn components_stand_under_each_other() {
    let (g, live, source) = round(BODIES);
    let above = |n: &str| live.object(n).unwrap().params["@under"]["value"].clone();
    assert_eq!(["arm", "hand", "knob", "arm/nail", "seen"].map(above), ["root", "arm", "frame", "arm/tip", "theirs"]);
    assert!(source.contains(":under (ref root)") && source.contains(":under (ref tip)"), "{source}");
    assert!(g.check_components().is_ok());
    // The cook model knows the dependency, and that nobody can say what follows from it.
    let cook = ok(tdl::cook::contract::Contracts::parse(&read("schemas/cook/offline.json")));
    let r = tdl::cook::network::Reading {
        contracts: &cook,
        trust: tdl::cook::contract::Level::Inferred,
        assume: &Default::default(),
        flags: &Default::default(),
        inputs: &Default::default(),
        cooking: true,
    };
    let n = tdl::cook::network::Network::build(&g.direct(target()), &r);
    let d = n.deps.iter().find(|d| d.to == n.index["main/hand"]).expect("a dependency");
    assert_eq!((d.from, d.asks, d.tells), (n.index["main/arm/@"], tdl::cook::Tri::Maybe, tdl::cook::Tri::Maybe));
    let with = |body: &str| {
        at(
            &format!(r#"(let [a (td/geometryCOMP :id "a") p (td/containerCOMP :id "p") b (td/baseCOMP :id "b") {body}] (outputs :x x))"#),
            OptLevel::O0,
        )
    };
    for (body, want) in [
        (r#"x (td/baseCOMP :id "x" :under (ref a))"#, "E302"),
        (r#"x (td/nullTOP :id "x" :under (ref a))"#, "E302"),
        (r#"x (td/cameraCOMP :id "x" :under (ref p))"#, "E210"),
        (r#"x (td/cameraCOMP :id "x" :under a)"#, "E210"),
        (r#"x (td/cameraCOMP :id "x" :under (ref b))"#, "E210"),
        // Each stands above the other.
        (
            r#"y (rec [[x COMP] (td/nullCOMP :id "x" :under (ref z)) [z COMP] (td/nullCOMP :id "z" :under (ref x))] {:x x}) x (get y :x)"#,
            "E410",
        ),
        // No wire leaves a component.
        (r#"y (component {:in (td/nullCOMP :id "x" :under (ref a))}) x (get y :in)"#, "E320"),
        (r#"y (component {:in (td/nullCOMP :id "deep")}) x (td/nullCOMP :id "x" :under (ref (get y :in)))"#, "E320"),
        (r#"x (td/nullCOMP :id "x" :under (ref (external "/project1/far" td/nullCOMP)))"#, "E320"),
    ] {
        assert_eq!(code(with(body)), want, "{body}");
    }
}

#[test]
fn a_component_that_the_program_takes_from_under_another_one_is_free() {
    let mut w = World::new(&ok(at(BODIES, OptLevel::O0)));
    let free = ok(at(&BODIES.replace(" :under (ref arm)", ""), OptLevel::O0));
    let p = ok(w.sync(&free, &Default::default()));
    let ops = serde_json::to_value(&p.operations).unwrap();
    assert_eq!((p.operations.len(), &ops[0]["field"], &ops[0]["mode"]), (1, &"@under".into(), &"default".into()), "{ops}");
    assert!(!w.object("main/hand").params.contains_key("@under"));
    // A person puts it under another one. That is an edit like that of a parameter.
    w.object("main/hand").params.insert("@under".into(), serde_json::json!({"mode": "constant", "value": "root"}));
    let m = w.merge(&ok(at(BODIES, OptLevel::O0)), &Default::default());
    assert!(m.conflicts.iter().any(|c| c.field.as_deref() == Some("par.@under")), "{:?}", m.conflicts);
}

/// A hip that follows where its own knee is. A real circle, which only an opaque value lets a program say.
const BENDS: &str = r#"(let [hip (td/boneCOMP :id "hip" :tx (opaque :expression "op('at')['tx']"))
      knee (td/boneCOMP :id "knee" :under (ref hip) :ry 5.0)
      hand (td/nullCOMP :id "hand" :under (ref knee))
      at (td/objectCHOP :id "at" :target (ref knee))]
  (outputs :a hand :b at))"#;

fn imported(live: &Snapshot) -> tdl::import::Imported {
    ok(tdl::import::import_for(live, "imported", "main", target(), Level::Open, &Default::default()))
}

#[test]
fn an_import_never_drops_the_component_above() {
    for level in [OptLevel::O0, OptLevel::O1] {
        let policy = Options { level, ..Options::default() };
        let mut w = World::new(&ok(at(BENDS, level)));
        // The bridge lists operators by name, and the order decides which reference of the circle cannot be said.
        w.live.objects.sort_by(|a, b| a.name.cmp(&b.name));
        let i = imported(&w.live);
        // Not every parent can be said in this circle, and one that cannot is kept in so many words.
        let said = i.source.matches(":under ").count();
        assert_eq!((said, i.source.contains(":under (keep-observed)")), (2, true), "{}\n{:#?}", i.source, i.report);
        let same = ok(native_at(&i.source, Level::Open, &policy)).graph;
        let p = ok(w.sync(&same, &Default::default()));
        assert!(p.operations.is_empty() && p.approvals_required.is_empty(), "{:#?}\n{}", p.operations, i.source);
        // A change of something else is only that, and the wire is still there.
        let next = i.source.replace(":ry 5.0", ":ry 6.0");
        let p = ok(w.sync(&ok(native_at(&next, Level::Open, &policy)).graph, &Default::default()));
        assert_eq!(p.operations.len(), 1, "{:#?}", p.operations);
        assert_eq!((w.object("main/knee").params["@under"]["value"].clone(), w.value("main/knee", "ry")), ("hip".into(), 6.0));
        // From here on it belongs to the person, also when the program says nothing about it any more.
        let silent = next.replace(" :under (keep-observed)", "");
        assert!(ok(w.sync(&ok(native_at(&silent, Level::Open, &policy)).graph, &Default::default())).operations.is_empty());
        assert_eq!(w.object("main/knee").params["@under"]["value"], "hip");
    }
}

#[test]
fn a_kept_component_above_stays_whatever_a_person_does() {
    let keep = BODIES.replace(":under (ref arm)", ":under (keep-observed)");
    let mut w = World::new(&ok(at(BODIES, OptLevel::O0)));
    let g = ok(at(&keep, OptLevel::O0));
    let m = w.merge(&g, &Default::default());
    assert!(m.conflicts.is_empty() && m.notes.iter().any(|n| n.contains("main/hand.par.@under is released")), "{:?}", m.notes);
    for above in [Some("arm"), Some("root"), None] {
        match above {
            Some(n) => drop(w.object("main/hand").params.insert("@under".into(), serde_json::json!({"mode": "constant", "value": n}))),
            None => drop(w.object("main/hand").params.remove("@under")),
        }
        assert!(ok(w.sync(&g, &Default::default())).operations.is_empty(), "{above:?}");
        assert_eq!(w.object("main/hand").params.get("@under").map(|v| v["value"].clone()), above.map(Into::into));
    }
    // Every form of a component takes it, and only where there is a connector at the top.
    let one = |x: &str| at(&format!("(outputs :x {x})"), OptLevel::O0);
    assert!(one(r#"(td/cameraCOMP :id "x" :under (keep-observed))"#).is_ok());
    assert!(
        at(
            r#"(let [b (component :class geometryCOMP :under (keep-observed) {:s (td/sphereSOP :id "s")})] (outputs :x (get b :s)))"#,
            OptLevel::O0
        )
        .is_ok()
    );
    assert_eq!(code(one(r#"(td/baseCOMP :id "x" :under (keep-observed))"#)), "E302");
    // The way to take a wire away is to leave it out, which the message says.
    let d = one(r#"(td/cameraCOMP :id "x" :under (reset-to-default))"#).unwrap_err();
    assert!(
        d.code == "E210" && d.fixes[0].message.contains("(keep-observed)") && d.fixes[0].message.contains("leave `:under` out"),
        "{d:?}"
    );
}

#[test]
fn a_component_does_not_go_while_a_kept_one_hangs_on_it() {
    let keep = BODIES.replace(":under (ref arm)", ":under (keep-observed)");
    let start = keep.find("arm (component").unwrap();
    let end = keep.find("hand (td/cameraCOMP").unwrap();
    let without = format!("{}{}", &keep[..start], &keep[end..]);
    let mut w = World::new(&ok(at(&keep, OptLevel::O0)));
    w.object("main/hand").params.insert("@under".into(), serde_json::json!({"mode": "constant", "value": "arm"}));
    let d = w.sync(&ok(at(&without, OptLevel::O0)), &Default::default()).unwrap_err();
    assert!(d.code == "E731" && d.message.contains("hand stands under it"), "{d}");
}

#[test]
fn an_operator_does_not_go_while_a_value_of_a_person_names_it() {
    let body = |a: &str, set: &str, out: &str| {
        at(&format!(r#"(let [{a} b (td/selectTOP :id "b" {set})] (outputs {out} :b b))"#), OptLevel::O0).map_err(|d| *d).unwrap()
    };
    let one = r#"a (td/constantTOP :id "a")"#;
    let values = [serde_json::json!({"mode": "constant", "value": "a"}), serde_json::json!({"mode": "expression", "expr": "op('a')"})];
    for set in [":top (keep-observed)", ""] {
        for v in &values {
            let mut w = World::new(&body(one, set, ":a a"));
            w.object("main/b").params.insert("top".into(), v.clone());
            let d = w.sync(&body("", set, ""), &Default::default()).unwrap_err();
            assert!(d.code == "E731" && d.message.contains("still used by b.top") && !d.fixes.is_empty(), "{set}: {d:?}");
        }
    }
    // What the program itself had set goes together with the operator that it named.
    let mut w = World::new(&body(one, ":top (ref a)", ":a a"));
    let p = ok(w.sync(&body("", "", ""), &Default::default()));
    assert_eq!(p.removed, ["main/a"]);
}

#[test]
fn a_removal_names_the_first_operator_of_a_person_that_uses_it() {
    let body = |more: &str| ok(at(&format!(r#"(let [a (td/constantCHOP :id "a") {more}] (outputs :a a))"#), OptLevel::O0));
    let inside = |b: &str| body(&format!(r#"c (component :id "c" (let [k (td/constantCHOP :id "k") {b}] k))"#));
    let full = inside(r#"b (td/constantCHOP :id "b")"#);
    let user = |name: &str, text: &str| Object {
        name: name.into(),
        class: "textDAT".into(),
        handle: Some(name.into()),
        content: Some(text.into()),
        ..Object::default()
    };
    let param = |v: Value| Object { params: BTreeMap::from([("p".into(), v)]), ..user("one", "") };
    let path = format!("{}/c/b", full.root);
    // The whole component goes, or only one operator in it, which a text has to name by its path.
    for (used, less, one) in [
        ("c", body(""), param(json!({"mode": "expression", "expr": "op('../c').x"}))),
        ("c", body(""), user("one", "print(c)")),
        ("c/b", inside(""), param(json!({"mode": "constant", "value": "c/b"}))),
        ("c/b", inside(""), param(json!({"mode": "constant", "value": path}))),
        ("c/b", inside(""), Object { inputs: vec![json!({"src": "c/b", "out": 0})], ..user("one", "") }),
    ] {
        let said = |users: &[&Object]| {
            let mut w = World::new(&full);
            w.live.objects.extend(users.iter().map(|o| (*o).clone()));
            w.sync(&less, &Default::default()).map_err(|d| format!("{} {}", d.code, d.message))
        };
        let two = user("two", used);
        let want = |by: &str| format!("E731 {used} is still used by the user operator {by}");
        assert_eq!(said(&[&one, &two]).unwrap_err(), want("one"));
        assert_eq!(said(&[&two, &one]).unwrap_err(), want("two"));
        // A part of a word is no use, and neither is an operator that uses only what stays.
        assert!(said(&[&user("other", "cb = abc + a")]).is_ok());
    }
}

#[test]
fn an_import_says_which_operators_of_the_program_it_would_lose() {
    let chain =
        r#"(let [a (td/constantCHOP :id "a") m (td/mathCHOP :id "m" :inputs [a]) n (td/nullCHOP :id "n" :inputs [m])] (outputs :n n))"#;
    let mut w = World::new(&ok(at(chain, OptLevel::O0)));
    // Somebody closes a circle, which no program can say.
    w.object("main/m").inputs = vec![serde_json::json!({"src": "n", "out": 0})];
    let said = |live: &Snapshot| imported(live).report.iter().filter(|l| l.contains("would remove it from the network")).count();
    assert_eq!(said(&w.live), 2);
    // The edit itself is never lost without a decision.
    let m = w.merge(
        &ok(at(
            &chain
                .replace(" n (td/nullCHOP :id \"n\" :inputs [m])", "")
                .replace(":n n", ":m a")
                .replace(" m (td/mathCHOP :id \"m\" :inputs [a])", ""),
            OptLevel::O0,
        )),
        &Default::default(),
    );
    assert!(m.conflicts.iter().any(|c| c.id == "main/m" && c.reason == "delete_edit"), "{:?}", m.conflicts);
    // Operators of a person are not touched by any plan, so there is nothing to warn of.
    for o in &mut w.live.objects {
        (o.logical_id, o.owner) = (None, None);
    }
    assert_eq!(said(&w.live), 0);
}

#[test]
fn a_new_component_has_no_wire_to_keep() {
    let w = World::new(&ok(at(r#"(outputs :a (td/nullCOMP :id "a"))"#, OptLevel::O0)));
    let g = ok(at(r#"(let [a (td/nullCOMP :id "a") b (td/cameraCOMP :id "b" :under (keep-observed))] (outputs :a a :b b))"#, OptLevel::O0));
    let m = w.merge(&g, &Default::default());
    assert!(m.notes.iter().any(|n| n.starts_with("main/b is new") && n.contains(":under (ref ...)")), "{:?}", m.notes);
}

#[test]
fn a_component_that_leaves_its_parent_is_told_how_to_stay() {
    let w = World::new(&ok(at(BODIES, OptLevel::O0)));
    let m = w.merge(&ok(at(&BODIES.replace(" :under (ref arm)", ""), OptLevel::O0)), &Default::default());
    let n = m.notes.iter().find(|n| n.starts_with("main/hand")).expect("a note");
    assert!(n.contains("arm") && n.contains(":under (keep-observed)"), "{n}");
}

#[test]
fn a_group_names_its_parameters() {
    let d = at(r#"(outputs :v (td/geometryCOMP :id "g" :t [1.0 2.0 3.0]))"#, OptLevel::O0).unwrap_err();
    assert!(d.code == "E302" && d.fixes[0].message.contains(":tx :ty :tz"), "{d:?}");
}
