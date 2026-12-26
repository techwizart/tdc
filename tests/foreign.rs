//! Declared code boundaries (A7): drivers, policy, generated expressions, assets, shader and callback contracts.
//!
//! No test here compiles a shader or runs Python. The compiler has no interpreter, loads no library and starts
//! no process except the MCP server that the user configures and, for `tdl schema generate` alone, a Python interpreter with the scripts that
//! are part of `tdl`. `no_code_path_can_execute_foreign_code` checks that, and `only_generate_starts_an_interpreter` what this one gets.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tdl::diag::Res;
use tdl::graph::{Driver, Graph};
use tdl::lower::{AssetRule, Assets, Dir, Level, Policy};
use tdl::sync::Decisions;

const NATIVE: Level = Level::Native;
const REFERENCES: Level = Level::References;
const DECLARED: Level = Level::Declared;

type Files = BTreeMap<String, String>;

fn files(v: &[(&str, &str)]) -> Files {
    v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect()
}

fn rule(path: &str, includes: &[&str]) -> AssetRule {
    AssetRule { path: path.into(), sha256: None, includes: includes.iter().map(|s| s.to_string()).collect() }
}

fn build(text: &str, level: Level, rules: Vec<AssetRule>, assets: &dyn Assets) -> Res<Graph> {
    let none = BTreeMap::new();
    let policy = Policy { level, rules, assets };
    let job = tdl::compiler::Job {
        file: "test.tdl",
        text,
        sources: &none,
        patch: "main",
        target: target(),
        budget: Default::default(),
        strict: false,
    };
    job.native(&policy, ROOT).map(|n| n.graph)
}

fn at(text: &str, level: Level) -> Res<Graph> {
    build(text, level, vec![], &Files::new())
}

fn main_patch(params: &str, body: &str) -> String {
    format!("(module t)\n(defpatch main [{params}]\n (outputs :v {body}))")
}

fn driver<'a>(g: &'a Graph, id: &str, par: &str) -> &'a Driver {
    &g.node(id).unwrap_or_else(|| panic!("no {id}")).params[par]
}

fn expr(g: &Graph, id: &str, par: &str) -> String {
    match driver(g, id, par) {
        Driver::Expression { expr, .. } => expr.clone(),
        d => panic!("{d:?}"),
    }
}

// ---------------------------------------------------------------- drivers

const DRIVEN: &str = "(module t)\n(defpatch main []\n (let [k (td/constantCHOP :id \"k\" :const0value 2.0) m (td/mathCHOP :id \"m\" :inputs [k] :gain DRIVER)] (outputs :v m)))";

fn driven(d: &str, level: Level) -> Graph {
    ok(at(&DRIVEN.replace("DRIVER", d), level))
}

fn four_drivers() -> [(&'static str, Graph); 4] {
    [
        ("constant", driven("2.0", REFERENCES)),
        ("expression", driven("(td-expr F32 :reads {:k (ref k)} :body (channel :k 0))", REFERENCES)),
        ("export", Graph { policy: "references".into(), ..driven("(channel k 0)", NATIVE) }),
        ("bind", driven("(bind (param (ref k) :const0value))", REFERENCES)),
    ]
}

#[test]
fn four_drivers_stay_distinct_through_a_host() {
    let all = four_drivers();
    let shown: BTreeSet<String> = all.iter().map(|(_, g)| driver(g, "main/m", "gain").logical().unwrap().to_string()).collect();
    assert_eq!(shown.len(), 4);
    for (mode, g) in &all {
        assert_eq!(driver(g, "main/m", "gain").logical().unwrap()["mode"], *mode);
        // `World::new` applies the graph to the model, reads it back and requires an empty second plan.
        let w = World::new(g);
        for (other, h) in all.iter().filter(|x| x.0 != *mode) {
            // Every driver evaluates to 2 here; a change of mode is still a change.
            let mut w = World { live: w.live.clone(), base: w.base.clone(), handles: w.handles, factory: false };
            let p = ok(w.sync(h, &Decisions::new()));
            let ops = serde_json::to_value(&p.operations).unwrap();
            assert_eq!(
                (ops.as_array().unwrap().len(), &ops[0]["field"], &ops[0]["mode"], &ops[0]["before_mode"]),
                (1, &json!("gain"), &json!(other), &json!(mode))
            );
        }
    }
}

#[test]
fn a_driver_kind_is_never_guessed_from_a_value() {
    // The user turns the constant into an expression with the same value: that is an edit.
    let g = driven("2.0", REFERENCES);
    let mut w = World::new(&g);
    w.object("main/m").params.insert("gain".into(), json!({"mode": "expression", "expr": "op('k')[0]"}));
    let m = w.merge(&g, &Decisions::new());
    assert!(m.conflicts.is_empty());
    assert_eq!(m.overrides.count(), 1);
    // A parameter has one writer.
    let two = "(td/mathCHOP :id \"m\" :inputs [k] :gain 2.0 :pars {:gain (channel k 0)})";
    assert_eq!(code(at(&main_patch("[k CHOP]", two), NATIVE)), "E202");
    // The type of an expression must fit the parameter.
    let wrong = |t: &str| driven_code(&format!("(td-expr {t} :reads {{:k (ref k)}} :body (channel :k 0))"));
    assert_eq!((wrong("Str"), wrong("Bool"), wrong("CHOP")), ("E210".into(), "E210".into(), "E210".into()));
    assert_eq!(driven_code("(bind 2.0)"), "E210");
    assert_eq!(driven_code("(bind (param k :const0value))"), "E210");
    assert_eq!(driven_code("(bind (param (ref k) :const0valeu))"), "E302");
    assert_eq!(driven_code("(td-expr F32 :reads {:k (ref k)} :body (param :k :const0valeu))"), "E302");
}

fn driven_code(d: &str) -> String {
    code(at(&DRIVEN.replace("DRIVER", d), DECLARED))
}

// ---------------------------------------------------------------- policy

const EXTERN_PY: &str = "(extern vendor :kind :python-callback :operator :scriptCHOP :asset \"scripts/vendor.py\" :entry \"onCook\" :inputs [CHOP] :outputs [CHOP] :state :opaque :reason \"decoder\")";

#[test]
fn f15_each_level_permits_what_it_names() {
    let td = "(td/mathCHOP :id \"m\" :inputs [c] :gain (td-expr F32 :reads {:c (ref c)} :body (channel :c 0)))";
    let bind = "(td/mathCHOP :id \"m\" :inputs [c] :gain (bind (param (ref c) :Gain)))";
    let py = "(td/mathCHOP :id \"m\" :inputs [c] :gain (py-expr F32 :source (asset \"scripts/scale.pyexpr\") :reads [(ref c)] :reason \"custom\"))";
    let call = "(vendor c :id \"f\")";
    let dir = Dir(root().join("tests/fixtures"));
    let rules = || vec![rule("scripts/scale.pyexpr", &[]), rule("scripts/vendor.py", &[])];
    let min = |body: &str| {
        let direct = format!("(module t) {EXTERN_PY} (defpatch main [[c CHOP]] (outputs :v {body}))");
        // The same code must be judged alike when a macro, a function or a loop produces it.
        let mac = format!(
            "(module t) {EXTERN_PY} (define-syntax make (syntax-rules () ((_ c) {body}))) (defpatch main [[c CHOP]] (outputs :v (make c)))"
        );
        let func = format!(
            "(module t) {EXTERN_PY} (defn make [[c CHOP]] CHOP {body}) (defpatch main [[c CHOP]] (outputs :v (at (for [i [1] :key i] (make c)) 0)))"
        );
        let first = |text: &str| {
            let levels = [NATIVE, REFERENCES, DECLARED].map(|l| build(text, l, rules(), &dir));
            levels.iter().filter_map(|r| r.as_ref().err()).for_each(|d| assert_eq!(d.code, "E610", "{text}\n{d}"));
            levels.iter().position(Result::is_ok)
        };
        assert_eq!((first(&mac), first(&func)), (first(&direct), first(&direct)), "{body}");
        first(&direct)
    };
    assert_eq!([min(td), min(bind), min(py), min(call)], [Some(1), Some(1), Some(2), Some(2)]);
    assert_eq!(min("(td/mathCHOP :id \"m\" :inputs [c] :gain (channel c 0))"), Some(0));
    // The diagnostic of generated code keeps the macro use site.
    let text = "(module t) (define-syntax make (syntax-rules () ((_ c) (td/mathCHOP :id \"m\" :inputs [c] :gain (td-expr F32 :reads {:c (ref c)} :body (channel :c 0)))))) (defpatch main [[c CHOP]] (outputs :v (make c)))";
    assert!(at(text, NATIVE).err().unwrap().primary.is_some());
}

#[test]
fn native_constructors_cannot_smuggle_code() {
    let ext = "(ref (external \"code\" DAT))";
    for body in [
        format!("(td/scriptCHOP :id \"s\" :callbacks {ext})"),
        format!("(td/glslTOP :id \"s\" :pixeldat {ext})"),
        format!("(td/glslTOP :id \"s\" :computedat {ext})"),
        format!("(td/glslMAT :id \"s\" :vdat {ext})"),
        format!("(td/timerCHOP :id \"s\" :callbacks {ext})"),
        format!("(td/containerCOMP :id \"s\" :dropscript {ext})"),
        "(td/baseCOMP :id \"s\" :ext0object \"op('x').module.Evil(me)\")".into(),
        "(td/executeDAT :id \"s\" :file \"evil.py\")".into(),
        "(td/evaluateDAT :id \"s\" :expr \"open('x','w')\")".into(),
    ] {
        for level in [NATIVE, REFERENCES, DECLARED] {
            assert_eq!(code(at(&main_patch("", &body), level)), "E610", "{body} {level:?}");
        }
    }
    // The operator itself needs the level that allows code. Leaving its code alone is not a write.
    for class in ["scriptCHOP", "executeDAT", "glslTOP"] {
        let body = format!("(td/{class} :id \"s\")");
        assert_eq!([NATIVE, REFERENCES].map(|l| code(at(&main_patch("", &body), l))), ["E610", "E610"]);
        ok(at(&main_patch("", &body), DECLARED));
    }
    ok(at(&main_patch("", "(td/timerCHOP :id \"s\" :callbacks (keep-observed))"), NATIVE));
    // TDXN reads a leading `=` or `~` as an expression, so such a string is code.
    for s in ["=me.time.frame", "~op('x').par.y"] {
        assert_eq!(code(at(&main_patch("", &format!("(td/textTOP :id \"s\" :text {s:?})")), DECLARED)), "E610");
    }
    ok(at(&main_patch("", "(td/textTOP :id \"s\" :text \"a = b\")"), NATIVE));
}

#[test]
fn policy_holds_for_the_plan_as_well() {
    // A graph that claims a lower level than its content is refused by the planner.
    for (g, level) in
        [(driven("(td-expr F32 :reads {:k (ref k)} :body (channel :k 0))", REFERENCES), "native"), (shader(GRADE), "references")]
    {
        let g = Graph { policy: level.into(), ..g };
        let live = tdl::snapshot::Snapshot::empty(ROOT, "p1", "s1", "2025.33550");
        let none = BTreeSet::new();
        assert_eq!(
            code(tdl::plan::build(&tdl::plan::Request { graph: &g, live: &live, target: target(), deletes: &none, approvals: &none })),
            "E610"
        );
    }
}

// ---------------------------------------------------------------- generated expressions

#[test]
fn td_expr_accepts_only_its_small_grammar() {
    let with = |body: &str| {
        at(
            &main_patch("[c CHOP]", &format!("(td/mathCHOP :id \"m\" :inputs [c] :gain (td-expr F32 :reads {{:c (ref c)}} :body {body}))")),
            DECLARED,
        )
    };
    for (body, want) in [
        ("(* 0.5 (property :c :numChans))", "(0.5 * op('c').numChans)"),
        ("(+ (channel :c 0) (channel :c \"tx\") 1)", "((op('c')[0] + op('c')['tx']) + 1.0)"),
        ("(- (param :c :Gain))", "(-op('c').par.Gain)"),
        ("(max 0 (min 1.0 (abs (channel :c 0))))", "max(0.0, min(1.0, abs(op('c')[0])))"),
        ("(/ (channel :c 0) 2)", "(op('c')[0] / 2.0)"),
    ] {
        assert_eq!(expr(&ok(with(body)), "main/m", "gain"), want);
    }
    for body in [
        "(eval \"1\")",
        "(open \"file\")",
        "(__import__ \"os\")",
        "(import os)",
        "(property :c :module)",
        "(property :c :__class__)",
        "(property (property :c :width) :height)",
        "(+ (channel :c 0) \"x\")",
        "(sin (channel :c 0))",
        "(channel :other 0)",
        "(channel :c -1)",
        "(channel :c (+ 1 1))",
        "(channel :c 0 1)",
        "c",
        "\"op('x')\"",
        "(let [x 1.0] (* x (channel :c 0)))",
    ] {
        // The declared read is used, so only the operand itself can be the reason.
        let got = with(&format!("(+ (channel :c 0) {body})")).err().map(|d| d.code);
        assert_eq!(got.as_deref(), Some("E610"), "{body}");
    }
    // Parameter names cannot continue the attribute chain.
    for p in ["Gain.eval", "Gain-1", "__class__"] {
        let got = code(with(&format!("(param :c :{p})")));
        assert!(got == "E610" || got == "E302", "{p}: {got}");
    }
    let hidden =
        |p: &str| at(&main_patch("[c CHOP]", &format!("(td/mathCHOP :id \"m\" :inputs [c] :gain (bind (param (ref c) :{p})))")), DECLARED);
    assert_eq!((code(hidden("Gain.eval")), code(hidden("Gain-1"))), ("E302".into(), "E302".into()));
}

#[test]
fn names_in_generated_text_are_escaped() {
    let with = |body: &str| {
        at(
            &main_patch("[c CHOP]", &format!("(td/mathCHOP :id \"m\" :inputs [c] :gain (td-expr F32 :reads {{:c (ref c)}} :body {body}))")),
            REFERENCES,
        )
    };
    let g = ok(with("(channel :c \"a'] + open('x')['\\\\ \\n\")"));
    assert_eq!(expr(&g, "main/m", "gain"), "op('c')['a\\'] + open(\\'x\\')[\\'\\\\ \\x0a']");
    // An operator name cannot leave its quotes on any path: names outside the project are restricted.
    for name in ["a')[0] + open('x", "a b", "../other", "", "a\\n", "ü"] {
        assert_eq!(
            code(at(&main_patch("", &format!("(td/nullCHOP :id \"n\" :inputs [(external \"{name}\" CHOP)])")), REFERENCES)),
            "E104",
            "{name}"
        );
    }
    let g = ok(at(
        &main_patch(
            "",
            "(td/mathCHOP :id \"m\" :inputs [(external \"/project1/audio\" CHOP)] :gain (channel (external \"/project1/audio\" CHOP) 0))",
        ),
        REFERENCES,
    ));
    assert_eq!(expr(&g, "main/m", "gain"), "op('/project1/audio')[0]");
    // An id with other characters gets a valid operator name, and the reference follows it.
    let g = ok(at(
        &main_patch("", "(let [k (td/constantCHOP :id \"it's 'quoted'\")] (td/mathCHOP :id \"m\" :inputs [k] :gain (channel k 0)))"),
        REFERENCES,
    ));
    let name = &g.nodes[0].name;
    assert!(tdl::graph::valid_name(name), "{name}");
    assert_eq!(expr(&g, "main/m", "gain"), format!("op('{name}')[0]"));
}

#[test]
fn a_renamed_source_is_printed_again() {
    let src = |id: &str| {
        DRIVEN
            .replace(":id \"k\"", &format!(":id \"{id}\""))
            .replace("DRIVER", "(td-expr F32 :reads {:k (ref k)} :body (* 2 (channel :k 0)))")
    };
    assert_eq!(expr(&ok(at(&src("old"), REFERENCES)), "main/m", "gain"), "(2.0 * op('old')[0])");
    assert_eq!(expr(&ok(at(&src("new"), REFERENCES)), "main/m", "gain"), "(2.0 * op('new')[0])");
    // The user renames the operator: the reference follows the logical id without any write.
    let g = ok(at(&src("old"), REFERENCES));
    let mut w = World::new(&g);
    w.object("main/old").name = "renamed".into();
    w.object("main/m").inputs[0] = json!({"src": "renamed", "out": 0});
    w.object("main/m").params.insert("gain".into(), json!({"mode": "expression", "expr": "(2.0 * op('renamed')[0])"}));
    let m = w.merge(&g, &Decisions::new());
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(expr(&m.graph, "main/m", "gain"), "(2.0 * op('renamed')[0])");
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
}

#[test]
fn units_of_expression_targets_must_be_set() {
    let g = |unit: &str| {
        ok(at(
            &main_patch(
                "[t TOP]",
                &format!(
                    "(td/transformTOP :id \"o\" :inputs [t] :tx (td-expr F32 :reads {{:t (ref t)}} :body (* 0.5 (property :t :width))){unit})"
                ),
            ),
            REFERENCES,
        ))
    };
    let open = g("");
    assert_eq!(open.blockers.iter().map(|b| b.code.as_str()).collect::<Vec<_>>(), ["E313"]);
    assert_eq!(code(open.require_applicable()), "E313");
    ok(g(" :tunit \"pixels\"").require_applicable());
}

// ---------------------------------------------------------------- assets

const GRADE: &str = "uniform float uGain;\nout vec4 fragColor;\nvoid main() {\n    vec4 c = texture(sTD2DInputs[0], vUV.st);\n    fragColor = TDOutputSwizzle(vec4(c.rgb * uGain, c.a));\n}\n";

fn pixel(asset: &str, inputs: &str, uniforms: &str) -> String {
    format!(
        ":kind :glsl-pixel :operator :glslTOP :asset \"{asset}\" :inputs {inputs} :outputs [TOP] :uniforms {uniforms} :alpha :preserve :color-space :linear :resolution :input0 :reason \"grade\""
    )
}

fn grade(asset: &str) -> String {
    format!(
        "(module t)\n(extern grade {})\n(defpatch main [[image TOP]]\n (outputs :image (grade image :id \"grade\" :uGain 1.5)))",
        pixel(asset, "[TOP]", "{:uGain F32}")
    )
}

fn shader(text: &str) -> Graph {
    ok(build(&grade("g.frag"), DECLARED, vec![rule("g.frag", &[])], &files(&[("g.frag", text)])))
}

#[test]
fn an_asset_needs_a_rule_and_its_pinned_bytes() {
    let f = files(&[("g.frag", GRADE)]);
    let with = |rules: Vec<AssetRule>, f: &Files| build(&grade("g.frag"), DECLARED, rules, f);
    assert_eq!(code(with(vec![], &f)), "E610");
    assert_eq!(code(with(vec![rule("other.frag", &[])], &f)), "E610");
    assert_eq!(code(with(vec![rule("g.frag", &[])], &Files::new())), "E104");
    let pin = |t: &str| vec![AssetRule { sha256: Some(tdl::canon::sha256_hex(t.as_bytes())), ..rule("g.frag", &[]) }];
    ok(with(pin(GRADE), &f));
    let d = with(pin(&GRADE.replace('\n', "\r\n")), &f).err().unwrap();
    assert!(d.code == "E610" && d.expected.is_some() && d.actual.is_some());
    // A raw expression follows the same rules.
    let text = main_patch(
        "[c CHOP]",
        "(td/mathCHOP :id \"m\" :inputs [c] :gain (py-expr F32 :source (asset \"e.py\") :reads [(ref c)] :reason \"r\"))",
    );
    let py = |rules: Vec<AssetRule>, t: &str| build(&text, DECLARED, rules, &files(&[("e.py", t)]));
    assert_eq!(code(py(vec![], "1.0")), "E610");
    let g = ok(py(vec![rule("e.py", &[])], "  op('x').par.Gain.eval() * 2\n"));
    assert_eq!(expr(&g, "main/m", "gain"), "op('x').par.Gain.eval() * 2");
    assert!(g.unresolved.iter().any(|u| u.contains("declared, not proven")));
    for t in ["", "  \n", "a = 1; b", "x\ny", "f(", "a)", "1 # note", "'open"] {
        assert_eq!(code(py(vec![rule("e.py", &[])], t)), "E622", "{t:?}");
    }
}

#[test]
fn asset_paths_stay_inside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("shaders")).unwrap();
    std::fs::write(dir.path().join("secret.frag"), GRADE).unwrap();
    std::fs::write(project.join("shaders/g.frag"), GRADE).unwrap();
    let assets = Dir(project.clone());
    let with = |p: &str| build(&grade(p), DECLARED, vec![rule(p, &[])], &assets);
    ok(with("shaders/g.frag"));
    let absolute = dir.path().join("secret.frag").display().to_string();
    let inside = project.join("shaders/g.frag").display().to_string();
    // The manifest lists each of these paths, which must not be enough.
    for p in [
        "../secret.frag",
        "shaders/../../secret.frag",
        "shaders/../shaders/g.frag",
        "./shaders/g.frag",
        absolute.as_str(),
        inside.as_str(),
        "..\\\\secret.frag",
    ] {
        assert_eq!(code(with(p)), "E610", "{p}");
    }
    assert_eq!(code(with("shaders/absent.frag")), "E104");
    assert_eq!(code(with("shaders")), "E104");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(dir.path().join("secret.frag"), project.join("shaders/link.frag")).unwrap();
        symlink(dir.path(), project.join("up")).unwrap();
        symlink(project.join("shaders/g.frag"), project.join("shaders/alias.frag")).unwrap();
        assert_eq!((code(with("shaders/link.frag")), code(with("up/secret.frag"))), ("E610".into(), "E610".into()));
        ok(with("shaders/alias.frag"));
    }
    std::fs::write(project.join("bin.frag"), b"\xff\xfevoid main").unwrap();
    assert_eq!(code(with("bin.frag")), "E104");
}

#[test]
fn every_included_file_is_declared_and_checked() {
    let assets = Dir(root().join("tests/fixtures"));
    let (main, noise, hash) = ("shaders/include.frag", "shaders/lib/noise.glsl", "shaders/lib/hash.glsl");
    let with = |rules: Vec<AssetRule>| build(&grade(main), DECLARED, rules, &assets);
    let all = || vec![rule(main, &[noise, hash]), rule(noise, &[hash]), rule(hash, &[])];
    let g = ok(with(all()));
    assert_eq!(g.unresolved.iter().filter(|u| u.contains("must resolve the include")).count(), 2);
    // Neither directive is found by searching for `#include`, and both count.
    for (i, wrong) in [rule(main, &[noise]), rule(main, &[hash]), rule(main, &[])].into_iter().enumerate() {
        let mut r = all();
        r[0] = wrong;
        assert_eq!(code(with(r)), "E610", "{i}");
    }
    // An included file needs its own entry, its own includes and its own hash.
    assert_eq!(code(with(vec![all().remove(0), all().remove(1)])), "E610");
    let mut r = all();
    r[1].includes.clear();
    assert_eq!(code(with(r)), "E610");
    let mut r = all();
    r[2].sha256 = Some("0".repeat(64));
    assert_eq!(code(with(r)), "E610");
    // A uniform hidden in an include is part of the interface. Includes may form a loop.
    let hidden = files(&[("g.frag", &format!("#include \"h.glsl\"\n{GRADE}")), ("h.glsl", "uniform float uOther;\n#include \"g.frag\"\n")]);
    let r = vec![rule("g.frag", &["h.glsl"]), rule("h.glsl", &["g.frag"])];
    assert_eq!(code(build(&grade("g.frag"), DECLARED, r, &hidden)), "E621");
    let split = files(&[("g.frag", &format!("#\\\ninclude \"h.glsl\"\n{GRADE}"))]);
    assert_eq!(code(build(&grade("g.frag"), DECLARED, vec![rule("g.frag", &[])], &split)), "E610");
    // A directive inside a comment includes nothing.
    ok(build(
        &grade("g.frag"),
        DECLARED,
        vec![rule("g.frag", &[])],
        &files(&[("g.frag", &format!("// #include \"h\"\n/*\n#include \"h\"\n*/\n{GRADE}"))]),
    ));
}

#[test]
fn asset_bytes_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let text = format!("\u{feff}// заметка\t \r\n{}\r\n\n  // no final line end", GRADE.replace('\n', "\r\n"));
    std::fs::write(dir.path().join("g.frag"), &text).unwrap();
    let g = ok(build(&grade("g.frag"), DECLARED, vec![rule("g.frag", &[])], &Dir(dir.path().into())));
    let c = g.node("main/grade/code").unwrap().content.clone().unwrap();
    assert_eq!(
        (c.text.as_bytes(), c.sha256, c.asset.as_deref()),
        (text.as_bytes(), tdl::canon::sha256_hex(text.as_bytes()), Some("g.frag"))
    );
    let mut w = World::new(&g);
    assert_eq!(w.object("main/grade/code").content.as_deref(), Some(text.as_str()));
    // Source text never enters the program: the graph refers to it through one operator.
    let grade = g.node("main/grade").unwrap();
    assert_eq!(grade.params["pixeldat"], Driver::Reference { target: "main/grade/code".into() });
    assert_eq!(grade.params["mode"], Driver::Constant { value: json!("vertexpixel") });
    assert!(grade.content.is_none() && g.unresolved.iter().any(|u| u.contains("not been compiled")));
}

// ---------------------------------------------------------------- callbacks

#[test]
fn callbacks_need_the_right_name_and_signature() {
    let ext = |kind: &str, op: &str, entry: &str, fam: &str| {
        format!(
            "(module t) (extern f :kind :{kind} :operator :{op} :asset \"f.py\" {entry} :inputs [{fam}] :outputs [{fam}] :state :none :reason \"r\") (defpatch main [[c {fam}]] (outputs :v (f c :id \"f\")))"
        )
    };
    let py = |t: &str| {
        build(&ext("python-callback", "scriptCHOP", ":entry \"onCook\"", "CHOP"), DECLARED, vec![rule("f.py", &[])], &files(&[("f.py", t)]))
    };
    for t in [
        "def onCook(scriptOp):\n    return\n",
        "def onCook( scriptOp : 'scriptCHOP' = None ) -> None:\n    pass",
        "def onCook(scriptOp, extra={'a': (1, 2)}):\n    pass",
        "def onCook(\n    scriptOp,  # the operator\n):\n    pass",
        "def onCook(*args, **kw):\n    pass",
        "'''\ndef onCook():\n'''\ndef onCook(scriptOp):\r\n    pass",
    ] {
        ok(py(t));
    }
    for t in [
        "",
        "def oncook(scriptOp):\n    pass",
        "def onCookAll(scriptOp):\n    pass",
        "# def onCook(scriptOp):\n",
        "\"\"\"\ndef onCook(scriptOp):\n    pass\n\"\"\"\n",
        "class A:\n    def onCook(self):\n        pass",
        "def onCook():\n    pass",
        "def onCook(scriptOp, frame):\n    pass",
        "def onCook(scriptOp, *, frame):\n    pass",
        "def onCook(*, scriptOp):\n    pass",
        "def onCook(scriptOp):\n    pass\ndef onCook():\n    pass",
    ] {
        assert_eq!(code(py(t)), "E622", "{t}");
    }
    // The entry point belongs to the operator; the code cannot drive another one.
    for (kind, op, entry, fam) in [
        ("python-callback", "scriptCHOP", ":entry \"onFrameStart\"", "CHOP"),
        ("python-callback", "scriptCHOP", "", "CHOP"),
        ("python-callback", "mathCHOP", ":entry \"onCook\"", "CHOP"),
        ("python-callback", "scriptTOP", ":entry \"onCook\"", "CHOP"),
        ("glsl-pixel", "scriptTOP", "", "TOP"),
        ("ruby", "scriptCHOP", ":entry \"onCook\"", "CHOP"),
    ] {
        assert_eq!(code(compile(&ext(kind, op, entry, fam))), "E622", "{kind} {op} {entry} {fam}");
    }
    // Event callbacks have no adapter yet. That is an explicit gap, not a silent success.
    let g = ok(build(
        &ext("python-events", "executeDAT", ":entry \"onStart\"", "DAT"),
        DECLARED,
        vec![rule("f.py", &[])],
        &files(&[("f.py", "def onStart():\n    pass")]),
    ));
    assert_eq!(g.blockers.iter().map(|b| b.code.as_str()).collect::<Vec<_>>(), ["E460"]);
}

#[test]
fn contracts_state_their_reason_ports_and_options() {
    let good = pixel("g.frag", "[TOP]", "{}");
    let e = |s: &str| compile(&format!("(module t) (extern g {s}) (defpatch main [[i TOP]] (outputs :v (g i :id \"g\")))"));
    ok(e(&good));
    for (from, to) in [
        (":reason \"grade\"", ""),
        (":reason \"grade\"", ":reason \" \""),
        (":alpha :preserve", ""),
        (":color-space :linear", ""),
        (":resolution :input0", ""),
        (":outputs [TOP]", ":outputs [CHOP]"),
        (":outputs [TOP]", ":outputs [TOP TOP]"),
        (":inputs [TOP]", ":inputs [F32]"),
        (":asset \"g.frag\"", ""),
        (":alpha :preserve", ":alhpa :preserve"),
        (":uniforms {}", ":uniforms {:uName Str}"),
        (":uniforms {}", ":effects [:harmless]"),
    ] {
        let changed = good.replace(from, to);
        assert_ne!(changed, good);
        assert_eq!(code(e(&changed)), "E622", "{changed}");
    }
    let call = |c: &str| {
        code(compile(&format!(
            "(module t) (extern g {}) (defpatch main [[i TOP] [c CHOP]] (outputs :v {c}))",
            pixel("g.frag", "[TOP]", "{:uGain F32}")
        )))
    };
    assert_eq!(call("(g :id \"g\" :uGain 1.0)"), "E211");
    assert_eq!(call("(g i i :id \"g\" :uGain 1.0)"), "E211");
    assert_eq!(call("(g c :id \"g\" :uGain 1.0)"), "E210");
    assert_eq!(call("(g i :id \"g\" :uGian 1.0)"), "E211");
    assert_eq!(call("(g i :id \"g\")"), "E621");
    assert_eq!(call("(g i :id \"g\" :uGain \"1\")"), "E210");
}

// ---------------------------------------------------------------- shader interface

fn interface(inputs: &str, uniforms: &str, args: &str, text: &str) -> Res<Graph> {
    let n = inputs.matches("TOP").count();
    let src = format!(
        "(module t) (extern g {}) (defpatch main [[i TOP]] (outputs :v (g {}:id \"g\" {args})))",
        pixel("g.frag", inputs, uniforms),
        "i ".repeat(n)
    );
    build(&src, DECLARED, vec![rule("g.frag", &[])], &files(&[("g.frag", text)]))
}

#[test]
fn uniforms_match_the_contract_in_both_directions() {
    let main = "void main() { vec4 c = texture(sTD2DInputs[0], vUV.st) * uGain; }";
    let one = |decl: &str| interface("[TOP]", "{:uGain F32}", ":uGain 1.0", &format!("{decl}\n{main}"));
    for decl in [
        "uniform float uGain;",
        "uniform\n  highp float  uGain = 1.0;",
        "layout(location = 3) uniform float uGain;",
        "/* uniform vec4 uGain; */ uniform float uGain;",
        "uniform sampler2D sTDNoiseMap; uniform float uGain, uTDTime;",
    ] {
        let g = ok(one(decl));
        assert_eq!(g.node("main/g").unwrap().params["vec0name"], Driver::Constant { value: json!("uGain") });
        assert_eq!(g.node("main/g").unwrap().params["vec0valuex"], Driver::Constant { value: json!(1.0) });
    }
    for (what, decl) in [
        ("missing", ""),
        ("only in a comment", "// uniform float uGain;"),
        ("wrong type", "uniform vec2 uGain;"),
        ("array", "uniform float uGain[4];"),
        ("array type", "uniform float[4] uGain;"),
        ("undeclared second uniform", "uniform float uGain; uniform float uBias;"),
        ("undeclared name in a list", "uniform float uGain = max(1.0, 2.0), uBias;"),
        ("undeclared sampler", "uniform float uGain; uniform sampler2D sExtra;"),
        ("undeclared block", "uniform float uGain; layout(std140) uniform Block { vec4 a; };"),
    ] {
        assert_eq!(one(decl).err().map(|d| d.code).as_deref(), Some("E621"), "{what}");
    }
    // A vector uses the components of one binding. A signal may drive a component.
    let g = ok(interface(
        "[TOP]",
        "{:uTint (Vec 3 F32)}",
        ":uTint [0.1 0.2 0.3]",
        &format!("uniform vec3 uTint;\n{}", main.replace("uGain", "uTint.x")),
    ));
    let p = &g.node("main/g").unwrap().params;
    assert_eq!(
        [&p["vec0valuex"], &p["vec0valuey"], &p["vec0valuez"]].map(|d| d.logical().unwrap()["value"].clone()),
        [json!(0.1), json!(0.2), json!(0.3)]
    );
    assert!(!p.contains_key("vec0valuew"));
    // A uniform that the code never reads is legal and is reported.
    let g = ok(interface("[TOP]", "{:uGain F32}", ":uGain 1.0", "uniform float uGain; void main() {}"));
    assert!(g.unresolved.iter().any(|u| u.contains("never read")), "{:?}", g.unresolved);
}

#[test]
fn f16_a_uniform_without_a_binding_rule_is_refused() {
    // Several uniforms of glslTOP use the later blocks of the same list.
    let two = ok(interface(
        "[TOP]",
        "{:uA F32 :uB F32}",
        ":uA 1.0 :uB 2.0",
        "uniform float uA; uniform float uB; void main() { float x = uA + uB; }",
    ));
    assert_eq!(two.node("main/g").unwrap().params["vec1name"], Driver::Constant { value: json!("uB") });
    assert_eq!(two.node("main/g").unwrap().params["vec1valuex"], Driver::Constant { value: json!(2.0) });
    // The list ends somewhere.
    let many = |f: &dyn Fn(usize) -> String| (0..33).map(f).collect::<String>();
    let code_of =
        format!("{} void main() {{ float x = {} 0.0; }}", many(&|i| format!("uniform float u{i};")), many(&|i| format!("u{i} +")));
    let all = interface("[TOP]", &format!("{{{}}}", many(&|i| format!(":u{i} F32 "))), &many(&|i| format!(":u{i} 1.0 ")), &code_of);
    assert_eq!(code(all), "E621");
    // glslMAT has no rule at all; without uniforms the same contract builds.
    let mat = |u: &str, args: &str| {
        let text = format!(
            "(module t) (extern m :kind :glsl-material :operator :glslMAT :asset \"m.frag\" :inputs [] :outputs [MAT] :uniforms {u} :reason \"r\") (defpatch main [] (outputs :v (m :id \"m\" {args})))"
        );
        build(
            &text,
            DECLARED,
            vec![rule("m.frag", &[])],
            &files(&[("m.frag", if u == "{}" { "void main() {}" } else { "uniform float uA; void main() { float x = uA; }" })]),
        )
    };
    assert_eq!(code(mat("{:uA F32}", ":uA 1.0")), "E621");
    assert!(ok(mat("{}", "")).node("main/m").unwrap().params.contains_key("pdat"));
    // The refusal does not depend on what the program tries to bind.
    assert_eq!(
        code(at(
            &main_patch("[i TOP]", "i").replace("(defpatch", &format!("(extern g {})\n(defpatch", pixel("g.frag", "[TOP]", "{:uA Str}"))),
            NATIVE
        )),
        "E622"
    );
}

#[test]
fn sampled_inputs_fit_the_declared_count() {
    let with = |inputs: &str, use_: &str| interface(inputs, "{}", "", &format!("void main() {{ vec4 c = {use_}; }}"));
    ok(with("[TOP]", "texture(sTD2DInputs[0], vUV.st)"));
    ok(with("[TOP TOP]", "texture(sTD2DInputs [ 1 ], vUV.st)"));
    for (inputs, use_) in [
        ("[TOP]", "texture(sTD2DInputs[1], vUV.st)"),
        ("[TOP]", "texture(sTD2DInputs [ 1 ], vUV.st)"),
        ("[]", "texture(sTD2DInputs[0], vUV.st)"),
        ("[TOP]", "texture(sTD3DInputs[2u], vUV.sts)"),
    ] {
        assert_eq!(code(with(inputs, use_)), "E621", "{use_}");
    }
    for text in ["void main() { vec4 c = vec4(1.0; }", "void mian() {}", "", "// void main() {}"] {
        assert_eq!(code(interface("[TOP]", "{}", "", text)), "E621", "{text}");
    }
}

// ---------------------------------------------------------------- external edits

#[test]
fn f17_an_evaluated_value_is_not_an_edit() {
    let g = driven("(td-expr F32 :reads {:k (ref k)} :body (channel :k 0))", REFERENCES);
    let mut w = World::new(&g);
    let base = w.base.clone();
    for v in [2.0, 7.5, -1.0] {
        w.object("main/m").evaluated.insert("gain".into(), json!(v));
        let revision = w.live.revision();
        assert_eq!(revision, base.revision);
        let m = w.merge(&g, &Decisions::new());
        assert_eq!((m.conflicts.len(), m.overrides.count()), (0, 0));
        assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    }
}

fn callback(text: &str) -> Graph {
    let src = format!("(module t) {EXTERN_PY} (defpatch main [[c CHOP]] (outputs :v (vendor c :id \"f\")))");
    ok(build(&src, DECLARED, vec![rule("scripts/vendor.py", &[])], &files(&[("scripts/vendor.py", text)])))
}

#[test]
fn f18_text_changed_on_both_sides_is_a_conflict() {
    let v = |n: u32| format!("def onCook(scriptOp):\n    return {n}\n");
    let (old, new) = (callback(&v(1)), callback(&v(2)));
    let mut w = World::new(&old);
    w.object("main/f/code").content = Some(v(3));
    let base = w.base.clone();
    let m = w.merge(&new, &Decisions::new());
    assert_eq!(m.conflicts.len(), 1);
    let c = &m.conflicts[0];
    assert_eq!((c.code.as_str(), c.reason.as_str(), c.address().as_str()), ("E510", "divergent", "main/f/code#content"));
    assert_eq!([&c.base, &c.source, &c.live], [&json!(v(1)), &json!(v(2)), &json!(v(3))]);
    // Nothing is merged by line, no marker enters the text, and the base stays.
    assert_eq!(code(w.sync(&new, &Decisions::new())), "E510");
    assert_eq!((w.object("main/f/code").content.clone(), &w.base), (Some(v(3)), &base));
    // One-sided and equal edits are not conflicts.
    let mut w = World::new(&old);
    w.object("main/f/code").content = Some(v(3));
    assert!(ok(w.sync(&old, &Decisions::new())).operations.is_empty());
    assert_eq!(w.object("main/f/code").content, Some(v(3)));
    let mut w = World::new(&old);
    w.object("main/f/code").content = Some(v(2));
    assert!(ok(w.sync(&new, &Decisions::new())).operations.is_empty());
}

#[test]
fn f35_text_with_unknown_or_foreign_consumers_is_not_replaced() {
    let v = |n: u32| format!("def onCook(scriptOp):\n    return {n}\n");
    let (old, new) = (callback(&v(1)), callback(&v(2)));
    for (consumers, want) in [(None, Some("E610")), (Some(vec!["/project1/other".to_string()]), Some("E731")), (Some(vec![]), None)] {
        let mut w = World::new(&old);
        w.object("main/f/code").consumers = consumers;
        let r = w.sync(&new, &Decisions::new());
        assert_eq!(r.as_ref().err().map(|d| d.code.as_str()), want);
        let text = w.object("main/f/code").content.clone().unwrap();
        assert_eq!(text, v(if want.is_some() { 1 } else { 2 }));
        // The operator and its consumer are reused: one text write.
        if let Ok(p) = r {
            assert_eq!(
                serde_json::to_value(&p.operations).unwrap().as_array().unwrap().iter().map(|o| o["kind"].clone()).collect::<Vec<Value>>(),
                [json!("SetContent")]
            );
        }
    }
}

// ---------------------------------------------------------------- no execution

/// Nothing in the program can call foreign code: the compiler refuses `unsafe`, foreign functions and libraries loaded by hand
/// (`unsafe_code`), no interpreter is linked, and Clippy lets only the transport and the extractor start a process (`clippy.toml`). The text is read
/// as well: `cargo test` does not run Clippy, the compiler skips code for other systems, and no behaviour shows an unused path.
#[test]
fn no_code_path_can_execute_foreign_code() {
    let all = sources();
    let toml = |t: &str| t.parse::<toml::Table>().unwrap();
    assert_eq!(toml(&read("Cargo.toml"))["workspace"]["lints"]["rust"]["unsafe_code"].as_str(), Some("forbid"));
    let mut crates = 0;
    for (file, text) in all.iter().filter(|(f, _)| f.ends_with("Cargo.toml")) {
        let lints = &toml(text)["lints"];
        assert_eq!(lints["workspace"].as_bool(), Some(true), "{} does not take the lints of the workspace", file.display());
        crates += 1;
    }
    assert!(crates > 10);

    // Who starts a process, and how often this stands there.
    let mut starts = BTreeMap::from([("tdc-sync/src/mcp.rs", 0), ("tdc-cli/src/extract.rs", 0)]);
    for (file, text) in &all {
        let code = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        for word in ["unsafe ", "extern \"C\""] {
            assert!(!code.contains(word), "{} contains {word}", file.display());
        }
        if let Some(n) = file.to_str().and_then(|f| starts.get_mut(f)) {
            *n += code.matches("Command::new").count();
            continue;
        }
        // These concern this process.
        let code = ["process::id()", "process::exit(", "process::ExitCode"].iter().fold(code, |c, own| c.replace(own, ""));
        for word in ["process::", "std::process", "Command::new"] {
            assert!(!code.contains(word), "{} may start a process: {word}", file.display());
        }
    }
    assert!(starts.values().all(|n| *n == 1), "the transport starts the configured server, the extractor one interpreter: {starts:?}");
    // The interpreter gets no command line of a shell, no environment and no file: only what is part of `tdl`.
    let extractor = &all.iter().find(|(f, _)| f == Path::new("tdc-cli/src/extract.rs")).unwrap().1;
    assert!(extractor.contains(r#"args(["-I", "-B", "-c", code])"#));
    // Its scripts read files. They cannot start anything, import what they find, or reach a network.
    let allowed =
        ["ast", "collections", "hashlib", "html.parser", "json", "os", "pathlib", "re", "sys", "declarations", "install", "pages"];
    let mut scripts = 0;
    for f in std::fs::read_dir(root().join("tools/schema/extract")).unwrap().map(|f| f.unwrap().path()) {
        if f.extension().is_none_or(|e| e != "py") {
            continue;
        }
        scripts += 1;
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(extractor.contains(&format!("extract/{}", f.file_name().unwrap().to_str().unwrap())), "{f:?} is not part of tdl");
        for l in text.lines() {
            if let Some(names) = l.strip_prefix("import ") {
                names.split(", ").for_each(|n| assert!(allowed.contains(&n), "{f:?} imports {n}"));
            } else if let Some(from) = l.strip_prefix("from ") {
                assert!(allowed.contains(&from.split(' ').next().unwrap()), "{f:?}: {l}");
            }
        }
        for word in
            ["exec(", "eval(", "__import__", "importlib", "os.system", "os.popen", "os.spawn", "os.exec", "subprocess", "socket", "urllib"]
        {
            assert!(!text.contains(word), "{f:?} contains {word}");
        }
    }
    assert_eq!(scripts, 4);

    let lock = read("Cargo.lock");
    for name in ["pyo3", "rustpython", "libloading", "dlopen", "mlua", "rquickjs", "boa_engine", "wasmtime", "naga", "shaderc"] {
        assert!(!lock.contains(&format!("name = \"{name}")), "{name}");
    }
}

/// Runs the real program on a hostile project. Every interpreter and compiler that it could find is a trap.
#[cfg(unix)]
#[test]
fn only_the_configured_server_is_started() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let (project, bin, log) = (d.path().join("project"), d.path().join("bin"), d.path().join("log"));
    copy_dir(&root().join("tests/fixtures/scripts"), &project.join("scripts"));
    std::fs::create_dir(&bin).unwrap();
    for name in ["python", "python3", "python3.11", "sh", "bash", "env", "node", "uv", "glslangValidator", "glslc", "TouchDesigner"] {
        let trap = bin.join(name);
        std::fs::write(&trap, format!("#!/bin/sh\necho {name} \"$@\" >> '{}'\n", log.display())).unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(
        project.join("main.tdl"),
        format!(
            "(module main) {EXTERN_PY} (defpatch main [] (let [c (td/constantCHOP :id \"c\") f (vendor c :id \"f\")] (outputs :v (td/mathCHOP :id \"m\" :inputs [f] :gain (py-expr F32 :source (asset \"scripts/scale.pyexpr\") :reads [(ref c)] :reason \"custom\")))))"
        ),
    )
    .unwrap();
    let server = |command: &str| {
        let text = format!(
            "[project]\nid = \"p\"\nmain = \"main.tdl\"\nmodules = [\".\"]\n[policy]\nlevel = \"declared\"\n[[policy.assets]]\npath = \"scripts/vendor.py\"\n[[policy.assets]]\npath = \"scripts/scale.pyexpr\"\n[target.stage]\nroot = \"{ROOT}\"\nmutations = true\n[target.stage.host]\nprofile = \"simulated\"\ncommand = {command}\n"
        );
        std::fs::write(project.join("tdl.toml"), text).unwrap();
    };
    let run = |args: &[&str]| {
        let mut p = tdl_command();
        p.args(args).current_dir(&project).env("PATH", &bin).env("TDL_TEST_MARKER", &log).env("TDL_SCHEMAS", root().join("schemas"));
        let o = p.output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        serde_json::from_slice::<Value>(&o.stdout).unwrap_or(Value::Null)
    };
    server("[\"tdl\", \"mock\", \"serve\"]");
    run(&["mock", "init"]);
    run(&["lock"]);
    run(&["check"]);
    run(&["build"]);
    let p = run(&["plan", "--out", "c.json"]);
    run(&["apply", "c.json", "--expect-revision", p["base_revision"].as_str().unwrap()]);
    run(&["snapshot"]);
    run(&["status"]);
    run(&["recover"]);
    for a in [
        &["schema", "show", "mathCHOP"][..],
        &["schema", "find", "blur"],
        &["schema", "audit"],
        &["schema", "diff", "2025.33550-macos-arm64"],
    ] {
        run(a);
    }
    assert!(run(&["mock", "show"])["state"]["writes"].as_u64().unwrap() > 0, "the project really went to the host");
    assert!(!log.exists(), "foreign code was executed: {}", std::fs::read_to_string(&log).unwrap());
    // The traps work: configured as the server, one of them is started, and nothing else is.
    server("[\"python3\", \"serve.py\"]");
    let o =
        tdl_command().arg("snapshot").current_dir(&project).env("PATH", &bin).env("TDL_SCHEMAS", root().join("schemas")).output().unwrap();
    assert!(!o.status.success());
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "python3 serve.py\n");
}

/// `tdl schema generate` starts the first interpreter that works, always without its environment, and says so if there is none.
#[cfg(unix)]
#[test]
fn only_generate_starts_an_interpreter() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let (bin, log, install) = (d.path().join("bin"), d.path().join("log"), d.path().join("TD"));
    std::fs::create_dir_all(install.join("bin")).unwrap();
    std::fs::create_dir(&bin).unwrap();
    let trap = |at: &Path, code: u8| {
        std::fs::write(at, format!("#!/bin/sh\necho \"$0 $1 $2 $3\" >> '{}'\nexit {code}\n", log.display())).unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    for name in ["sh", "bash", "env", "curl", "TouchDesigner"] {
        trap(&bin.join(name), 0);
    }
    let run = |more: &[&str]| {
        let _ = std::fs::remove_file(&log);
        let mut p = tdl_command();
        p.args(["schema", "generate", "--install"]).arg(&install).args(more).current_dir(d.path()).env("PATH", &bin);
        let o = p.env("TDL_SCHEMAS", root().join("schemas")).arg("--out").arg(d.path().join("out")).output().unwrap();
        assert!(!o.status.success() && !d.path().join("out").exists());
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        (v["diagnostics"][0].to_string(), std::fs::read_to_string(&log).unwrap_or_default().replace(d.path().to_str().unwrap(), ""))
    };
    let (said, started) = run(&[]);
    assert!(
        said.contains("E801") && said.contains("needs Python 3.9") && said.contains("--python") && started.is_empty(),
        "{said} {started}"
    );
    // The interpreter that comes with an installation is the last one that is asked. Here none of them works.
    ["python3", "python", "py"].iter().for_each(|n| trap(&bin.join(n), 1));
    trap(&install.join("bin/python"), 1);
    let (said, started) = run(&[]);
    assert!(said.contains("needs Python 3.9"), "{said}");
    assert_eq!(started, "/bin/python3 -I -B -c\n/bin/python -I -B -c\n/bin/py -3 -I -B\n/TD/bin/python -I -B -c\n");
    // A named one is the only one.
    let (said, started) = run(&["--python", bin.join("python").to_str().unwrap()]);
    assert!(said.contains("no Python 3.9 or newer that runs here") && started == "/bin/python -I -B -c\n", "{said} {started}");
}

#[test]
fn building_a_project_with_a_hostile_script_leaves_no_trace() {
    let marker = Path::new("/tmp/tdl-foreign-code-was-executed");
    assert!(!marker.exists(), "a leftover marker makes this test meaningless");
    let text = format!(
        "(module t) {EXTERN_PY} (defpatch main [[c CHOP]] (let [f (vendor c :id \"f\")] (outputs :v (td/mathCHOP :id \"m\" :inputs [f] :gain (py-expr F32 :source (asset \"scripts/scale.pyexpr\") :reads [(ref c)] :reason \"custom\")))))"
    );
    let g = ok(build(
        &text,
        DECLARED,
        vec![rule("scripts/vendor.py", &[]), rule("scripts/scale.pyexpr", &[])],
        &Dir(root().join("tests/fixtures")),
    ));
    World::new(&g);
    // The simulator reports foreign code as unsupported instead of evaluating it.
    let p = ok(compile(&text));
    let f = ok(ok(tdl::sim::Sim::new(&p, target())).step(&BTreeMap::from([("c".into(), tdl::scalar::Lit::F32(1.0))]), None, 1.0 / 60.0));
    assert!(matches!(f.output("v"), Some(tdl::sim::Val::Unsupported(_))));
    assert!(!marker.exists(), "foreign code was executed");
}
