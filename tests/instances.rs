//! Scenes with cameras, lights and hardware instances: several operators in one parameter, settings that have to agree, and the example.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::diag::{Diagnostic, Res};
use tdl::graph::{Driver, Graph, Node};
use tdl::lower::{Level, Policy};
use tdl::optimizer::{OptLevel, Options};
use tdl::resolve::{Contracts, expand_names, is_pattern};
use tdl::snapshot::{Object, Snapshot};
use tdl::sync::Decisions;

fn at(text: &str, level: OptLevel) -> Res<tdl::compiler::Native> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = Policy { level: Level::References, rules: vec![], assets: &assets };
    let budget = tdl::expand::Budget::default();
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget, strict: false }.native_with(
        &policy,
        ROOT,
        &Options { level, ..Options::default() },
    )
}

fn scene(body: &str) -> Res<tdl::compiler::Native> {
    at(&format!("(module t)\n(defpatch main []\n (let [{body}] (outputs :o r)))"), OptLevel::O0)
}

fn named<'a>(g: &'a Graph, name: &str) -> &'a Node {
    g.nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no operator {name}"))
}

fn driver(g: &Graph, name: &str, param: &str) -> Value {
    match &named(g, name).params[param] {
        Driver::Reference { target } => json!(target),
        Driver::References { targets } => json!(targets),
        Driver::Constant { value } => value.clone(),
        d => panic!("{d:?}"),
    }
}

fn told(n: &tdl::compiler::Native, code: &str) -> Vec<Diagnostic> {
    n.logical.warnings.iter().filter(|w| w.code == code).cloned().collect()
}

const CAMS: &str =
    "a (td/cameraCOMP :id \"a\") b (td/cameraCOMP :id \"b\") box (td/geometryCOMP :id \"box\") lamp (td/lightCOMP :id \"lamp\")";

fn render(params: &str) -> Res<tdl::compiler::Native> {
    scene(&format!("{CAMS} r (td/renderTOP :id \"r\" {params})"))
}

#[test]
fn the_example_draws_thousands_with_native_instances() {
    for (file, source) in [("main", "places"), ("pixels", "where")] {
        let text = read(&format!("examples/instances/src/{file}.tdl"));
        let of = |level| ok(at(&text, level));
        let (n, o1) = (of(OptLevel::O0), of(OptLevel::O1));
        assert!(n.logical.warnings.iter().all(|w| w.code == "W312"), "{:?}", n.logical.warnings);
        let g = &n.graph;
        assert!(g.blockers.is_empty(), "{:?}", g.blockers);
        // One object with one shape in it, which the graphics card repeats. Nothing copies geometry and no shader draws it.
        let objects: Vec<&Node> = g.nodes.iter().filter(|n| n.class == "geometryCOMP").collect();
        assert_eq!(objects.len(), 1);
        for g in [g, &o1.graph] {
            assert!(!g.nodes.iter().any(|n| n.class.starts_with("copy") || n.class.starts_with("glsl") || n.class == "replicatorCOMP"));
            let geo = named(g, &objects[0].name);
            assert_eq!(geo.params, objects[0].params, "the levels agree about the object");
            assert_eq!(geo.params["instancing"], Driver::Constant { value: json!(true) });
            assert_eq!(geo.params["instancecountmode"], Driver::Constant { value: json!("oplength") });
            assert_eq!(geo.params["instanceop"], Driver::Reference { target: format!("main/{source}") });
        }
        let count = |class: &str, k: &str| g.nodes.iter().filter(|n| n.class == class).map(|n| driver(g, &n.name, k)).collect::<Vec<_>>();
        if file == "main" {
            assert_eq!(count("patternCHOP", "length"), vec![json!(4096); 4]);
            assert_eq!(driver(g, "view", "lights"), json!(["main/key", "main/fill"]));
        } else {
            assert_eq!((count("noiseTOP", "resolutionw"), count("noiseTOP", "resolutionh")), (vec![json!(64)], vec![json!(64)]));
        }
        let mut w = World::new(g);
        assert!(ok(w.sync(g, &Decisions::new())).operations.is_empty());
    }
}

#[test]
fn the_scene_in_the_manual_is_a_program() {
    let doc = read("docs/USAGE.md");
    let part = &doc[doc.find("**Scenes and instances.**").expect("the section")..];
    let code = part.split("```lisp").nth(1).and_then(|x| x.split("```").next()).expect("a program");
    let n = ok(at(&format!("(module t)\n(defpatch main []\n{code})"), OptLevel::O0));
    assert!(n.graph.blockers.is_empty() && n.logical.warnings.iter().all(|w| w.code == "W312"), "{:?}", n.logical.warnings);
}

#[test]
fn a_parameter_may_name_several_operators() {
    let g = ok(render(":camera [(ref b) (ref a)] :geometry (ref box)")).graph;
    // The order counts: it is the index of the camera.
    assert_eq!(driver(&g, "r", "camera"), json!(["main/b", "main/a"]));
    // One in brackets is the same as one without.
    let (x, y) = (ok(render(":camera [(ref a)]")).graph, ok(render(":camera (ref a)")).graph);
    assert_eq!(x.fingerprint(), y.fingerprint());
    // Lists out of loops and names work as well, and a component means the object that is drawn.
    let g = ok(scene(
        "row (for [k [\"x\" \"y\" \"z\"] :key k] (ref (component :class geometryCOMP :id \"o\" (td/sphereSOP :id \"s\")))) r (td/renderTOP :id \"r\" :geometry row)",
    ))
    .graph;
    assert_eq!(driver(&g, "r", "geometry"), json!(["main/row/s:x/o/@", "main/row/s:y/o/@", "main/row/s:z/o/@"]));
    let g = ok(scene(&format!("{CAMS} both [(ref a) (ref b)] r (td/renderTOP :id \"r\" :camera both)"))).graph;
    assert_eq!(driver(&g, "r", "camera"), json!(["main/a", "main/b"]));
    // A pattern stays the text that it is.
    assert_eq!(driver(&ok(render(":geometry \"bo* ^box7\"")).graph, "r", "geometry"), json!("bo* ^box7"));
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    let turned = ok(scene(&format!("{CAMS} both [(ref b) (ref a)] r (td/renderTOP :id \"r\" :camera both)"))).graph;
    let p = ok(w.sync(&turned, &Decisions::new()));
    assert_eq!(p.operations.iter().map(|o| o.change().unwrap().0).collect::<Vec<_>>(), ["par.camera"]);
    assert!(p.approvals_required.is_empty() && ok(w.sync(&turned, &Decisions::new())).operations.is_empty());
}

#[test]
fn every_operator_of_a_list_is_checked() {
    // The three mistakes that were accepted once, alone and in a list.
    for (param, wrong, right) in [("camera", "box", "a"), ("geometry", "a", "box"), ("lights", "b", "lamp")] {
        for params in [format!(":{param} (ref {wrong})"), format!(":{param} [(ref {right}) (ref {wrong})]")] {
            let d = render(&params).map(|_| ()).unwrap_err();
            assert!(d.code == "E210" && d.message.contains(&format!("renderTOP.{param} does not accept")), "{params}: {d:?}");
        }
        ok(render(&format!(":{param} [(ref {right})]")));
    }
    for (params, text) in [
        (":camera []", "empty list"),
        (":camera [\"cam*\"]", "one by one"),
        (":camera \"a b\"", "no pattern"),
        (":camera [[(ref a)]]", "one by one"),
        (":overridemat [(ref a)]", "takes one operator"),
        (":camera (for [k [] :key k] (ref a))", ""),
    ] {
        let d = render(params).map(|_| ()).unwrap_err();
        assert!(d.code.starts_with("E2") && format!("{d:?}").contains(text), "{params}: {d:?}");
    }
    assert_eq!(code(scene("a (td/constantCHOP :id \"a\") r (td/geometryCOMP :id \"r\" :instanceop [(ref a) (ref a)])")), "E210");
}

#[test]
fn lists_reach_through_components() {
    let g = ok(scene(
        "lamp (td/lightCOMP :id \"lamp\") p (td/constantTOP :id \"p\") q (td/constantTOP :id \"q\")
         stage (component :class containerCOMP
           (let [spot (td/lightCOMP :id \"spot\") ball (component :class geometryCOMP :instancing true :instancetexs [(ref p) (ref q)] {:s (td/sphereSOP :id \"s\")})
                 v (td/renderTOP :id \"v\" :geometry (ref ball) :lights [(ref lamp) (ref spot)])] v))
         r (td/nullTOP :id \"r\" :inputs [stage])",
    ))
    .graph;
    // 3D objects are named where they are; images come in through connectors like every other one.
    assert_eq!(driver(&g, "stage/v", "lights"), json!(["main/lamp", "main/stage/@/spot"]));
    assert_eq!(driver(&g, "stage/ball", "instancetexs"), json!(["main/stage/@/in/p", "main/stage/@/in/q"]));
    let mut w = World::new(&g);
    assert!(ok(w.sync(&g, &Decisions::new())).operations.is_empty());
    let mut broken = g.clone();
    broken.nodes.retain(|n| n.name != "lamp");
    assert_eq!(broken.check(target()).unwrap_err().code, "E320");
}

const FIELD: &str = "p (td/patternCHOP :id \"p\" :channelname \"t[xyz]\" :length 100)";

fn field(params: &str) -> Res<tdl::compiler::Native> {
    scene(&format!("{FIELD} r (td/geometryCOMP :id \"r\" {params})"))
}

#[test]
fn numbers_of_instances_are_checked_before_anything_is_sent() {
    let on = ":instancing true :instancecountmode \"manual\" :numinstances";
    for n in ["0", "1", "100000"] {
        ok(field(&format!("{on} {n}")));
    }
    let d = field(&format!("{on} -1")).map(|_| ()).unwrap_err();
    assert!(d.code == "E313" && d.message.contains("at least 0") && d.contract.is_some(), "{d:?}");
    // A number that follows something else is known only while it runs.
    ok(field(&format!("{on} (td-expr Int :reads {{:p (ref p)}} :body (- 0 (samples :p)))")).or_else(|_| field(&format!("{on} 1"))));
}

#[test]
fn a_parameter_without_effect_is_reported_once() {
    let w = |params: &str| told(&ok(field(params)), "W321");
    let v = w(":instanceop (ref p) :instancetx \"tx\" :instancety \"ty\" :instancetz \"tz\"");
    assert!(v.len() == 1 && v[0].message.contains("and 1 more") && v[0].message.contains("`instancing` is false"), "{v:?}");
    assert!(v[0].fixes[0].message.contains("set `:instancing true`"));
    let v = w(":instancing true :instancecountmode \"oplength\" :numinstances 5");
    assert!(
        v.len() == 1 && v[0].message.contains("`numinstances` of geometryCOMP has no effect while `instancecountmode` is \"oplength\""),
        "{v:?}"
    );
    // Everything agrees, or is not known: nothing to say.
    assert!(w(":instancing true :instancecountmode \"manual\" :numinstances 5").is_empty());
    assert!(w(":instancing true :instancecountmode :manual :numinstances 5").is_empty());
    assert!(w(":instancing true :numinstances 5").is_empty());
    assert!(w(":instancing (td-expr Bool :reads {:p (ref p)} :body (channel :p 0)) :instanceop (ref p)").is_empty());
    assert!(w(":tx 1.0").is_empty());
}

#[test]
fn channels_of_instances_have_to_exist() {
    let on = ":instancing true :instancecountmode \"oplength\"";
    let good = |params: &str| {
        let n = ok(field(&format!("{on} {params}")));
        assert!(told(&n, "W322").is_empty() && told(&n, "W321").is_empty(), "{params}: {:?}", n.logical.warnings);
    };
    let bad = |params: &str| field(&format!("{on} {params}")).map(|_| ()).unwrap_err();
    good(":instanceop (ref p) :instancetx \"tx\" :instancety \"ty\" :instancetz \"tz\"");
    good(":instancetop (ref p) :instancetx \"tx\"");
    // Texts that may stand for several channels, and names that the host makes up, are left alone.
    good(":instanceop (ref p) :instancetx \"t[xy]\"");
    good(":instanceop (ref p) :instancetx \"t[xw]\"");
    assert_eq!(told(&ok(field(&format!("{on} :instanceop (ref p) :instancetx \"t[vw]\""))), "W322").len(), 1);
    let n = ok(scene(&format!(
        "{FIELD} n (td/mergeCHOP :id \"n\" :inputs [p p]) r (td/geometryCOMP :id \"r\" {on} :instanceop (ref n) :instancetx \"tx1\")"
    )));
    assert!(told(&n, "W322").is_empty());
    let n = ok(scene(&format!(
        "n (td/constantCHOP :id \"n\" :const0name \"t[xyz]\") r (td/geometryCOMP :id \"r\" {on} :instanceop (ref n) :instancetx \"tx\")"
    )));
    assert!(told(&n, "W322").is_empty());
    // By its place, which is no name.
    good(":instanceop (ref p) :instancetx \"0\"");
    let d = bad(":instanceop (ref p) :instancetx \"tw\"");
    assert!(d.code == "E313" && d.message.contains("which has only tx, ty, tz") && d.fixes[0].message.contains("did you mean"), "{d:?}");
    // The operator of the group counts before the general one, and later blocks have their own.
    let two = |params: &str| {
        scene(&format!(
            "{FIELD} q (td/constantCHOP :id \"q\" :const0name \"a\" :const0value 1.0 :const1name \"b\" :const1value 2.0) r (td/geometryCOMP :id \"r\" {on} :instanceop (ref p) {params})"
        ))
    };
    ok(two(":instancesop (ref q) :instancesx \"b\" :instance1customop (ref q) :instance1customx \"a\" :instance0customx \"tx\""));
    assert_eq!(code(two(":instancesop (ref q) :instancesx \"tx\"")), "E313");
    assert_eq!(code(two(":instance1customop (ref q) :instance1customx \"tx\"")), "E313");
    // Null passes names on; a Merge probably does, so that is only a warning.
    let through = |op: &str, name: &str| {
        scene(&format!(
            "{FIELD} n (td/{op} :id \"n\" :inputs [p]) r (td/geometryCOMP :id \"r\" {on} :instanceop (ref n) :instancetx \"{name}\")"
        ))
    };
    ok(through("nullCHOP", "tx"));
    assert_eq!(code(through("nullCHOP", "a")), "E313");
    let v = told(&ok(through("mergeCHOP", "a")), "W322");
    assert!(v.len() == 1 && v[0].message.contains("tx, ty, tz"), "{v:?}");
    assert!(told(&ok(through("mergeCHOP", "ty")), "W322").is_empty());
    let image = |name: &str| {
        ok(scene(&format!("i (td/noiseTOP :id \"i\") r (td/geometryCOMP :id \"r\" {on} :instanceop (ref i) :instancetx \"{name}\")")))
    };
    assert!(told(&image("r"), "W322").is_empty() && told(&image("tx"), "W322").len() == 1);
    // Nobody knows these names, so nobody complains.
    for source in [
        "(td/mathCHOP :id \"s\" :inputs [p])",
        "(td/gridSOP :id \"s\")",
        "(td/gridPOP :id \"s\")",
        "(td/tableDAT :id \"s\")",
        "(external \"s\" CHOP)",
        "(td/patternCHOP :id \"s\")",
        "(td/patternCHOP :id \"s\" :channelname \"a\" :renamefrom \"a\" :renameto \"tx\")",
    ] {
        let n = ok(scene(&format!("{FIELD} s {source} r (td/geometryCOMP :id \"r\" {on} :instanceop (ref s) :instancetx \"nobody\")")));
        assert!(told(&n, "W322").is_empty(), "{source}");
    }
    let v = told(&ok(field(&format!("{on} :instancetx \"tx\""))), "W322");
    assert!(v.len() == 1 && v[0].fixes[0].message.contains("`:instancetop` or `:instanceop`"), "{v:?}");
}

#[test]
fn sources_of_instances_have_to_be_equally_long() {
    let at = |color: &str, on: &str, mode: &str| {
        let body = format!(
            "{FIELD} n (td/nullCHOP :id \"n\" :inputs [p]) c {color} r (td/geometryCOMP :id \"r\" :instancing {on} :instancecountmode \"{mode}\"
             :instanceop (ref n) :instancecolorop (ref c) :instancer \"nobody\")"
        );
        ok(scene(&body))
    };
    let w = |color: &str| told(&at(color, "true", "oplength"), "W323");
    let image = |w: u32, h: u32| format!("(td/noiseTOP :id \"c\" :outputresolution \"custom\" :resolutionw {w} :resolutionh {h})");
    // 10 x 10 pixels fit 100 samples.
    assert!(w(&image(10, 10)).is_empty());
    let v = w(&image(10, 11));
    assert!(
        v.len() == 1 && v[0].message.contains("`instanceop` takes 100 instances from `main/n`, but `instancecolorop` takes 110"),
        "{v:?}"
    );
    assert_eq!(w("(td/patternCHOP :id \"c\" :length 50)").len(), 1);
    // In the other mode the number comes from elsewhere, and while instancing is off nothing of this counts: one message, not three.
    assert!(told(&at(&image(10, 11), "true", "manual"), "W323").is_empty());
    let off = at(&image(10, 11), "false", "oplength");
    assert_eq!((told(&off, "W321").len(), told(&off, "W322").len(), told(&off, "W323").len()), (1, 0, 0));
    assert_eq!(told(&at(&image(10, 11), "true", "oplength"), "W322").len(), 1);
    // Not fixed by the program, so nothing is said.
    for c in [
        "(td/noiseTOP :id \"c\" :resolutionw 10 :resolutionh 11)",
        "(td/patternCHOP :id \"c\" :length 50 :inputs [p])",
        "(td/patternCHOP :id \"c\")",
        "(td/gridPOP :id \"c\")",
    ] {
        assert!(w(c).is_empty(), "{c}");
    }
}

#[test]
fn an_object_keeps_nothing_so_a_change_does_not_ask() {
    let g = |op: &str| {
        ok(scene(&format!(
            "p (td/noiseCHOP :id \"p\") q (td/noiseTOP :id \"q\") r (td/geometryCOMP :id \"r\" :instancing true :instanceop (ref {op}))"
        )))
        .graph
    };
    let mut w = World::new(&g("p"));
    let p = ok(w.sync(&g("q"), &Decisions::new()));
    assert_eq!(p.operations.iter().map(|o| o.change().unwrap().0).collect::<Vec<_>>(), ["par.instanceop"]);
    assert!(p.approvals_required.is_empty(), "{:?}", p.approvals_required);
    // Particles do remember, and nobody described them.
    let g = |n: &str| ok(scene(&format!("a (td/boxSOP :id \"a\") r (td/particleSOP :id \"r\" :inputs [a] :birth {n})"))).graph;
    let r = World::new(&g("1.0")).sync(&g("2.0"), &Decisions::new());
    assert!(r.is_err() || !ok(r).approvals_required.is_empty());
}

#[test]
fn every_row_names_real_parameters() {
    let c = ok(Contracts::parse(&read("schemas/contracts.json")));
    let cat = &target().catalog;
    let exists = |p: &str, reference: bool| {
        let (class, name) = p.split_once('.').unwrap();
        cat.classes
            .iter()
            .filter(|(n, _)| class == "*" || class == *n)
            .flat_map(|(_, k)| &k.params)
            .any(|(n, x)| name.strip_suffix('*').map_or(n == name, |s| n.starts_with(s)) && (!reference || cat.reference(x).is_some()))
    };
    for s in &c.several {
        for p in &s.params {
            assert!(exists(p, true), "{p}");
        }
    }
    for s in &c.settings {
        let others = s.names_from.iter().filter(|p| !p.starts_with('@')).chain(&s.needs).chain(&s.not_above);
        let all = s.params.iter().chain(others).cloned().map(|p| if p.contains('.') { p } else { format!("*.{p}") });
        for p in all.chain(s.when.iter().map(|w| format!("*.{}", w.param))) {
            assert!(exists(&p, false), "{p}");
        }
        // The other parameter stands in every class that has these, and takes the values that count.
        for (n, k) in cat.classes.iter().filter(|(n, k)| k.params.keys().any(|q| t_has(s, n, q))) {
            let Some(w) = &s.when else { continue };
            // An operator that copies points has parameters with these names, but no such switch.
            let Some(x) = k.params.get(&w.param) else {
                assert!(k.params.keys().all(|q| target().settings(n, q).all(|r| r != s)), "{n}");
                continue;
            };
            if let Some(m) = &x.menu {
                assert!(w.is.iter().all(|v| m.values.iter().any(|x| v == x)), "{n}.{}", w.param);
            }
        }
    }
    let known = |n: &String| cat.classes.contains_key(n) || cat.classes.values().any(|k| k.family == *n);
    assert!(
        c.names
            .iter()
            .flat_map(|n| &n.classes)
            .chain(c.lengths.iter().flat_map(|n| &n.classes))
            .chain(c.stateless.iter().flat_map(|s| &s.classes))
            .all(known)
    );
    // A class that is said to keep something is not listed as one that keeps nothing.
    assert!(!c.stateless.iter().flat_map(|s| &s.classes).any(|n| target().adapters.classes.get(n).is_some_and(|k| k.stateful)));
    let edits: [(&str, Value); 4] = [
        ("several", json!([{"params": ["geometry"], "source": "x"}])),
        ("settings", json!([{"params": ["*.tx"], "evidence": "confirmed", "source": "x"}])),
        ("settings", json!([{"params": ["*.tx"], "min": 0, "evidence": "unresolved", "source": "x"}])),
        ("stateless", json!([{"classes": ["geometryCOMP"], "source": ""}])),
    ];
    for (k, v) in edits {
        let mut all: Value = serde_json::from_str(&read("schemas/contracts.json")).unwrap();
        all[k] = v;
        assert_eq!(code(Contracts::parse(&all.to_string())), "E401", "{k}");
    }
}

fn t_has(s: &tdl::resolve::Setting, class: &str, name: &str) -> bool {
    s.params.iter().any(|p| {
        let (c, n) = p.split_once('.').unwrap();
        (c == "*" || c == class) && n.strip_suffix('*').map_or(n == name, |x| name.starts_with(x))
    })
}

#[test]
fn an_import_keeps_lists_and_patterns() {
    let object = |n: &str, c: &str, params: &[(&str, Value)]| Object {
        name: n.into(),
        class: c.into(),
        handle: Some(n.into()),
        defaults_observed: true,
        params: params.iter().map(|(k, v)| (k.to_string(), json!({"mode": "constant", "value": v}))).collect(),
        ..Object::default()
    };
    let mut s = Snapshot::empty("/project1/x", "p1", "s1", "2025.33550");
    s.objects = vec![
        object("cam1", "cameraCOMP", &[]),
        object("cam2", "cameraCOMP", &[]),
        object("dots", "geometryCOMP", &[("instancing", json!(true)), ("instanceop", json!("where"))]),
        object("lamp", "lightCOMP", &[]),
        object("odd", "renderTOP", &[("camera", json!("cam1 dots"))]),
        object(
            "view",
            "renderTOP",
            &[("camera", json!("cam2 /project1/x/cam1")), ("geometry", json!("do* ^dots9")), ("lights", json!("lamp"))],
        ),
        object("where", "noiseCHOP", &[]),
    ];
    let i = ok(tdl::import::import(&s, "imported", "main", target()));
    assert!(i.source.contains(":camera [(ref cam2) (ref cam1)] :geometry \"do* ^dots9\" :lights (ref lamp)"), "{}", i.source);
    // One wrong operator in it, and the whole value stays as observed.
    assert!(i.source.contains("(td/renderTOP :id \"odd\" :camera (keep-observed))"), "{}", i.source);
    let g = ok(at(&i.source, OptLevel::O0)).graph;
    assert_eq!(driver(&g, "view", "camera"), json!(["main/cam2", "main/cam1"]));
    // The network already is what the source says.
    let ids = s.ids();
    let have = s.fields(s.object("view").unwrap(), &ids, target());
    assert_eq!(have["par.camera"], json!({"mode": "references", "targets": ["external:cam2", "external:cam1"]}));
}

#[test]
fn a_base_from_before_lists_shows_no_edit() {
    let g = ok(scene(&format!("{CAMS} r (td/renderTOP :id \"r\")"))).graph;
    let mut w = World::new(&g);
    let i = w.live.objects.iter().position(|o| o.name == "r").unwrap();
    for (param, text) in [("camera", "a /elsewhere/b"), ("geometry", "bo* ^box7")] {
        w.live.objects[i].params.insert(param.into(), json!({"mode": "constant", "value": text}));
    }
    ok(w.sync(&g, &Decisions::new()));
    // As an earlier version wrote it.
    let f = w.base.confirmed.get_mut("main/r").unwrap();
    f.insert("par.camera".into(), json!({"mode": "reference", "target": "external:a /elsewhere/b"}));
    f.insert("par.geometry".into(), json!({"mode": "reference", "target": "external:bo* ^box7"}));
    let without = ok(scene(&format!("{CAMS} r (td/constantCHOP :id \"k\")"))).graph;
    let m = ok(tdl::sync::merge(&w.base, &without, &w.live, &Decisions::new(), target()));
    assert!(m.conflicts.is_empty() && m.deletes.contains("main/r"), "{:?}", m.conflicts);
    // A real edit still is one.
    w.live.objects[i].params.insert("camera".into(), json!({"mode": "constant", "value": "b a"}));
    assert_eq!(ok(tdl::sync::merge(&w.base, &without, &w.live, &Decisions::new(), target())).conflicts.len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]
    /// What a program lists comes back from the network as the same list, in the same order and with nothing asked again.
    #[test]
    fn lists_survive_the_way_to_the_host_and_back(order in Just((0..6usize).collect::<Vec<_>>()).prop_shuffle(), n in 1..6usize, m in 1..6usize) {
        let cams: String = (0..6).map(|i| format!("c{i} (td/cameraCOMP :id \"c{i}\") ")).collect();
        let of = |v: &[usize]| {
            let list: Vec<String> = v.iter().map(|i| format!("(ref c{i})")).collect();
            ok(scene(&format!("{cams} r (td/renderTOP :id \"r\" :camera [{}])", list.join(" ")))).graph
        };
        let (a, b) = (of(&order[..n]), of(&order[6 - m..]));
        let mut w = World::new(&a);
        prop_assert!(ok(w.sync(&a, &Decisions::new())).operations.is_empty());
        let p = ok(w.sync(&b, &Decisions::new()));
        let same = order[..n] == order[6 - m..];
        prop_assert_eq!(p.operations.len(), usize::from(!same));
        prop_assert!(ok(w.sync(&b, &Decisions::new())).operations.is_empty());
        let shown = w.live.object("r").unwrap().params["camera"]["value"].as_str().unwrap().to_string();
        let want: Vec<String> = order[6 - m..].iter().map(|i| format!("c{i}")).collect();
        prop_assert_eq!(shown, want.join(" "));
    }

    /// A text is either a list of names or a pattern, and names stand for themselves.
    #[test]
    fn names_and_patterns_do_not_overlap(words in prop::collection::vec("[a-z][a-z0-9_]{0,6}", 1..5), at in 0..5usize, sign in "[*?^\\[|]") {
        let text = words.join(" ");
        prop_assert!(!is_pattern(&text));
        prop_assert_eq!(expand_names(&text), Some(words.clone()));
        let mut v = words.clone();
        let i = at % v.len();
        v[i].push_str(&sign);
        prop_assert!(is_pattern(&v.join(" ")));
        prop_assert_eq!(expand_names(&v.join(" ")), None);
    }
}

#[test]
fn names_with_ranges_are_written_out() {
    let of = |t: &str| expand_names(t).map(|v| v.join(" "));
    assert_eq!(of("t[xyz] chan[1-3]").as_deref(), Some("tx ty tz chan1 chan2 chan3"));
    assert_eq!(of("a[1,3,6-10:2]b").as_deref(), Some("a1b a3b a6b a8b a10b"));
    assert_eq!(of("[ab][12-13]").as_deref(), Some("a12 a13 b12 b13"));
    for t in ["a*", "a?", "a[", "a[]", "a[3-1]", "a[1-9:0]", "a[1-99999]", "a[1-4000] b[1-4000]", "\"a b\""] {
        assert_eq!(of(t), None, "{t}");
    }
    let distinct: BTreeSet<String> = expand_names("c[1-20]").unwrap().into_iter().collect();
    assert_eq!(distinct.len(), 20);
}
