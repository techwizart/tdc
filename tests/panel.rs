//! Interactive components: the library module `tdl.panel`, the example, feedback loops and switches that belong to people.
mod common;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;
use tdl::diag::Res;
use tdl::graph::{Driver, Graph, Node};
use tdl::lower::{Level, Policy};
use tdl::optimizer::{OptLevel, Options};
use tdl::sync::Decisions;

fn at(text: &str, level: OptLevel) -> Res<tdl::compiler::Native> {
    let libs: BTreeMap<String, String> = tdl::project::LIBRARY.iter().map(|m| (m.0.into(), m.1.into())).collect();
    let assets = BTreeMap::from([("shaders/line.frag".to_string(), read("examples/paint/shaders/line.frag"))]);
    let policy = Policy { level: Level::Open, rules: vec![], assets: &assets };
    let budget = tdl::expand::Budget::default();
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget, strict: false }.native_with(
        &policy,
        ROOT,
        &Options { level, ..Options::default() },
    )
}

fn graph(body: &str) -> Graph {
    ok(at(&format!("(module t)\n(use tdl.forms :as f)\n(use tdl.panel :as mouse)\n(defpatch main []\n {body})"), OptLevel::O0)).graph
}

fn named<'a>(g: &'a Graph, name: &str) -> &'a Node {
    g.nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no operator {name}"))
}

#[test]
fn the_example_is_complete_at_both_levels() {
    let text = read("examples/paint/src/main.tdl");
    let (a, b) = (ok(at(&text, OptLevel::O0)), ok(at(&text, OptLevel::O1)));
    assert!(a.graph.blockers.is_empty() && b.graph.blockers.is_empty(), "{:?}", a.graph.blockers);
    assert!(a.logical.warnings.iter().all(|w| w.code == "W312"), "{:?}", a.logical.warnings);
    // What a person sees and touches is the same at both levels.
    for n in ["easel", "easel/glass", "easel/surface", "easel/switch", "easel/last", "easel/canvas", "easel/hand_stroke"] {
        assert_eq!(named(&a.graph, n).params, named(&b.graph, n).params, "{n}");
    }
    // Two shaders at most: one draws the brush, its second use the preview. Everything else is an operator that people can change.
    assert_eq!(a.graph.nodes.iter().filter(|n| n.class == "glslTOP").count(), 2);
    assert!(!a.graph.nodes.iter().any(|n| n.class.starts_with("script") || n.class.contains("execute")));
}

#[test]
fn every_feedback_loop_has_a_wire() {
    let g = graph(
        "(let [a (td/noiseTOP :id \"a\") t (f/with-feedback \"t\" a [last] (td/compositeTOP :id \"t\" :inputs [a last] :operand \"add\"))] (outputs :t t))",
    );
    let f = g.nodes.iter().find(|n| n.class == "feedbackTOP").unwrap();
    assert_eq!(f.inputs[0].as_ref().unwrap().src, "main/a");
    // The language's own state is the same operator, as large as the image that it is like.
    let text = "(module t)\n(defpatch main [[x TOP]]\n (state h TOP :init (black-like x) :clock :frame :key \"h\")\n (let [i (cross x (prev h) :amount 0.5)] (next h i) (outputs :v i)))";
    let g = ok(at(text, OptLevel::O0)).graph;
    let f = g.nodes.iter().find(|n| n.class == "feedbackTOP").unwrap();
    let source = |n: &Node| g.node(&n.inputs[0].as_ref().unwrap().src).unwrap().clone();
    // It starts black, not with that image, because TouchDesigner shows the input in the first frame.
    let black = source(f);
    assert_eq!((black.params["opacity"].clone(), source(&black).class.as_str()), (Driver::Constant { value: json!(0.0) }, "inTOP"));
    // The form from before the start image says what is missing.
    let old = "(module t)\n(use tdl.forms :as f)\n(defpatch main []\n (let [t (f/with-feedback \"t\" [last] (td/levelTOP :id \"t\" :inputs [last]))] (outputs :t t)))";
    assert!(at(old, OptLevel::O0).map(|_| ()).unwrap_err().message.contains("needs the image that starts the loop"));
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn a_new_size_of_a_loop_asks() {
    let of = |size: u32, through: &str, gain: f32| {
        graph(&format!(
            "(let [blank (td/constantTOP :id \"blank\" :outputresolution \"custom\" :resolutionw {size} :resolutionh 100) {through}
               r (rec [[last TOP] (td/feedbackTOP :id \"last\" :inputs [start] :top (ref mix)) [mix TOP] (td/levelTOP :id \"mix\" :inputs [last] :brightness1 {gain:?})] mix)]
               (outputs :r r))"
        ))
    };
    let (direct, null) = ("start blank", "start (td/nullTOP :id \"start\" :inputs [blank])");
    for through in [direct, null] {
        let mut w = World::new(&of(100, through, 0.5));
        // Another part of the loop changes: the image goes on.
        assert!(ok(w.sync(&of(100, through, 0.7), &Decisions::new())).approvals_required.is_empty());
        let live = w.live.clone();
        let next = of(200, through, 0.7);
        let p = ok(tdl::client::plan_change(
            &next,
            Some(&w.base),
            &live,
            &Default::default(),
            &Decisions::new(),
            &Default::default(),
            target(),
        ))
        .change
        .unwrap()
        .plan;
        assert!(p.approvals_required.contains("state:main/last"), "{:?}", p.approvals_required);
        assert!(p.notes.iter().any(|n| n.contains("may lose the image")), "{:?}", p.notes);
    }
}

#[test]
fn the_size_of_a_loop_is_followed_through_components() {
    let approvals = |a: &str, b: &str| {
        let w = World::new(&graph(a));
        let p = ok(tdl::client::plan_change(
            &graph(b),
            Some(&w.base),
            &w.live,
            &Default::default(),
            &Decisions::new(),
            &Default::default(),
            target(),
        ));
        p.change.unwrap().plan.approvals_required.into_iter().filter(|a| a.ends_with("/last")).collect::<Vec<_>>()
    };
    let blank = |w: u32| {
        format!("(td/constantTOP :id \"blank\" :outputresolution \"custom\" :resolutionw {w} :resolutionh 9 :format \"rgba8fixed\")")
    };
    let ring = |start: &str| {
        format!(
            "(rec [[last TOP] (td/feedbackTOP :id \"last\" :inputs [{start}] :top (ref mix)) [mix TOP] (td/levelTOP :id \"mix\" :inputs [last])] mix)"
        )
    };
    // The empty image outside, the loop inside; and the other way round.
    let inside = |w| format!("(let [b {} c (component {})] (outputs :c c))", blank(w), ring("b"));
    assert_eq!(approvals(&inside(9), &inside(10)), ["state:main/c/@/last"]);
    let outside = |w| {
        format!(
            "(let [k (td/noiseTOP :id \"k\") b (component (td/compositeTOP :id \"x\" :inputs [{} k] :operand \"add\")) r {}] (outputs :r r))",
            blank(w),
            ring("b")
        )
    };
    assert_eq!(approvals(&outside(9), &outside(10)), ["state:main/last"]);
    // An operator with a size and a format of its own decides alone, whatever comes into it.
    let own = |w| {
        format!(
            "(let [a (td/noiseTOP :id \"a\" :outputresolution \"custom\" :resolutionw {w} :resolutionh 9) b (td/levelTOP :id \"b\" :inputs [a] :outputresolution \"custom\" :resolutionw 5 :resolutionh 5 :format \"rgba8fixed\") r {}] (outputs :r r))",
            ring("b")
        )
    };
    assert!(approvals(&own(9), &own(10)).is_empty());
}

#[test]
fn a_personal_flag_counts_only_for_new_operators() {
    let of = |v: &str| graph(&format!("(let [p (td/containerCOMP :id \"p\" :flags {{{v}}})] (outputs :p p))"));
    let g = of(":active-viewer true");
    assert_eq!(named(&g, "p").params["@flag.activeViewer"], Driver::Constant { value: json!(true) });
    let mut w = World::new(&g);
    w.live.objects.iter_mut().for_each(|o| {
        o.flags.insert("activeViewer".into(), false);
    });
    for next in [&g, &of(":active-viewer false"), &of("")] {
        let p = ok(tdl::client::plan_change(
            next,
            Some(&w.base),
            &w.live,
            &Default::default(),
            &Decisions::new(),
            &Default::default(),
            target(),
        ));
        let p = p.change.unwrap();
        assert!(
            p.plan.operations.is_empty() && p.overrides.count() == 0 && p.plan.notes.is_empty(),
            "{:?} {:?}",
            p.plan.operations,
            p.plan.notes
        );
    }
}

#[test]
fn the_library_comes_with_the_program() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let copy = |f: &str| std::fs::write(dir.join(f), read(&format!("examples/paint/{f}"))).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("shaders")).unwrap();
    ["tdl.toml", "src/main.tdl", "shaders/line.frag"].into_iter().for_each(copy);
    let run = || {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_tdl"))
            .args(["--schemas"])
            .arg(root().join("schemas"))
            .arg("check")
            .current_dir(dir)
            .output()
            .unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned())
    };
    assert_eq!(run().0, Some(0), "{}", run().1);
    // A file of the project with the same name comes first.
    std::fs::create_dir_all(dir.join("lib/tdl")).unwrap();
    std::fs::write(dir.join("lib/tdl/panel.tdl"), "(module tdl.panel)\n(def other 1.0)\n").unwrap();
    let t = read("examples/paint/tdl.toml").replace("main = \"src/main.tdl\"", "main = \"src/main.tdl\"\nmodules = [\"lib\"]");
    std::fs::write(dir.join("tdl.toml"), t).unwrap();
    let (c, out) = run();
    assert!(c != Some(0) && out.contains("pointer"), "{out}");
}

#[test]
fn a_fill_that_does_not_exist_and_wrong_menus_are_refused() {
    let p = |fill: &str| {
        at(
            &format!(
                "(module t)\n(use tdl.panel :as mouse)\n(defpatch main []\n (let [g (td/containerCOMP :id \"g\") s (td/constantTOP :id \"s\") m (td/constantCHOP :id \"m\") h (mouse/pointer (ref g) (ref s) m {fill:?})] (outputs :o (get h :now))))"
            ),
            OptLevel::O0,
        )
    };
    ok(p("best"));
    assert!(p("cover").map(|_| ()).unwrap_err().message.contains("the fill is one of"));
    let m = |body: &str| {
        at(
            &format!(
                "(module t)\n(defpatch main []\n (component [how (choice \"a\" [\"a\" \"b\"]) much (slider 0.5 0.0 1.0)]\n  (let [c (td/constantCHOP :id \"c\" :const0value (td-expr F32 :body {body}))] (outputs :c c))))"
            ),
            OptLevel::O0,
        )
    };
    let g = ok(m("(* 2.0 (menu-index how))")).graph;
    assert!(
        matches!(&named(&g, "c").params["const0value"], Driver::Expression { expr, .. } if expr == "(2.0 * parent().par.How.menuIndex)")
    );
    for wrong in ["(menu-index much)", "(menu-index 1)", "(menu-index how how)", "(* 2.0 how)"] {
        assert_eq!(code(m(wrong)), "E610", "{wrong}");
    }
}

#[test]
fn code_calls_a_component_around_it_parent() {
    use tdl::graph::{call, called};
    for (from, to, text) in [
        ("a", ".", "parent()"),
        ("box/a", ".", "parent(2)"),
        ("box/a", "box", "parent()"),
        ("box/in/a", "box", "parent(2)"),
        ("box/in/a", "box/in", "parent()"),
        ("box/a", "box/b", "op('b')"),
        ("box/a", "other", "op('../other')"),
        ("boxes/a", "box", "op('../box')"),
        ("a", "box/b", "op('box/b')"),
    ] {
        assert_eq!((call(from, to).as_str(), called(from, text).as_deref()), (text, Some(to)), "{from} {to}");
    }
    for text in ["parent(3)", "parent(0)", "parent(x)", "me", "op(b)"] {
        assert_eq!(called("box/a", text), None, "{text}");
    }
}
