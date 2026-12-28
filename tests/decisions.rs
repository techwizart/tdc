//! One fact, several consumers: the compiler, the strict check of documents and `schema show` ask `tdc-schema::resolve::values` and have to come to
//! the same decision. Where one of them only mentions what another keeps to itself, the table says so.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::expand::Budget;
use tdl::resolve::Contracts;
use tdl::schema::{Catalog, Evidence, Fact, Menu, Target};
use tdl::tdxn;

/// The target of the tests with another state of its catalog.
fn changed(change: impl FnOnce(&mut Catalog)) -> Target {
    let (mut c, a) = target().clone().into_parts();
    change(&mut c);
    ok(Target::new(c, a)).with_contracts(&ok(Contracts::parse(&read("schemas/contracts.json"))))
}

/// What the compiler says about a body of `main`: the code of the error, or those of all warnings.
fn compiler(t: &Target, body: &str) -> Result<Vec<String>, String> {
    let text = format!("(module t)\n(defpatch main []\n  {body})");
    let (libs, budget) = (BTreeMap::new(), Budget::default());
    let job = tdl::compiler::Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: t, budget, strict: false };
    job.logical().map(|l| l.warnings.iter().map(|w| w.code.clone()).collect()).map_err(|d| d.code.clone())
}

/// The same for a document: the code of the error, or everything that stays open.
fn document(t: &Target, operators: Value) -> Result<Vec<String>, String> {
    let doc = json!({"format": "tdxn", "version": "2.2", "generator": "test", "td_build": "2025.33550", "network_path": ROOT,
        "options": {"include_dat_content": true}, "operators": operators});
    tdxn::validate(&doc, t).map_err(|d| d.code.clone())
}

/// A decision: refused with this code, or accepted, with this warning of the compiler and this word in what the document leaves open.
enum Want {
    Refused(&'static str),
    Taken { warns: Option<&'static str>, open: Option<&'static str> },
}

#[track_caller]
fn agree(what: &str, want: &Want, compiled: Result<Vec<String>, String>, read: Result<Vec<String>, String>) {
    match want {
        Want::Refused(code) => {
            assert_eq!(compiled, Err(code.to_string()), "{what}: compiler");
            assert_eq!(read, Err(code.to_string()), "{what}: document");
        }
        Want::Taken { warns, open } => {
            let (compiled, read) = (compiled.expect(what), read.expect(what).join("\n"));
            // Warnings about other things may stand beside it.
            for code in ["W311", "W312", "W324"] {
                assert_eq!(compiled.iter().any(|c| c == code), *warns == Some(code), "{what}: compiler {compiled:?}");
            }
            match open {
                Some(word) => assert!(read.contains(word), "{what}: document {read}"),
                None => assert_eq!(read, "", "{what}: document"),
            }
        }
    }
}

const QUIET: Want = Want::Taken { warns: None, open: None };

#[test]
fn a_menu_means_the_same_everywhere() {
    let menu = |closed, evidence| {
        Some(Menu {
            values: vec!["off".into(), "add".into()],
            closed,
            evidence,
            source: "test".into(),
            numbers: None,
            labels: BTreeMap::new(),
        })
    };
    let mentioned = |warns, open| Want::Taken { warns: Some(warns), open: Some(open) };
    for (what, menu, word, want) in [
        ("listed", menu(true, Evidence::Declared), "add", QUIET),
        ("listed in an open menu", menu(false, Evidence::Hint), "add", QUIET),
        ("closed", menu(true, Evidence::Declared), "brandnew", Want::Refused("E313")),
        ("closed by TouchDesigner", menu(true, Evidence::Observed), "brandnew", Want::Refused("E313")),
        ("open", menu(false, Evidence::Hint), "brandnew", mentioned("W311", "brandnew")),
        ("open, though measured", menu(false, Evidence::Observed), "brandnew", mentioned("W311", "brandnew")),
        ("unknown", None, "brandnew", mentioned("W312", "menu names are not known")),
    ] {
        let t = changed(|c| c.classes.get_mut("mathCHOP").unwrap().params.get_mut("chopop").unwrap().menu = menu);
        let body = format!("(let [c (td/constantCHOP :id \"c\") m (td/mathCHOP :id \"m\" :inputs [c] :chopop \"{word}\")] (outputs :m m))");
        let doc = json!([{"name": "c", "type": "constantCHOP"}, {"name": "m", "type": "mathCHOP", "inputs": ["c"], "parameters": {"chopop": word}}]);
        agree(what, &want, compiler(&t, &body), document(&t, doc));
    }
}

#[test]
fn a_range_means_the_same_everywhere() {
    let unit = json!([0.0, 1.0]);
    let above = json!([0.0, null]);
    for (what, range, evidence, x, want, shown) in [
        ("inside", &unit, Evidence::Declared, "0.5", QUIET, "0.0..1.0"),
        ("the end belongs to it", &unit, Evidence::Declared, "1.0", QUIET, "0.0..1.0"),
        ("declared", &unit, Evidence::Declared, "7.0", Want::Refused("E313"), "0.0..1.0"),
        // TouchDesigner takes such a value and moves it.
        ("measured", &unit, Evidence::Observed, "7.0", Want::Taken { warns: Some("W324"), open: Some("outside the range") }, "0.0..1.0"),
        // Only the document lists every doubt. The compiler does not bother a person with a sentence of the help.
        ("from the help", &unit, Evidence::Hint, "7.0", Want::Taken { warns: None, open: Some("outside the range") }, "0.0..1.0"),
        ("one end is open", &above, Evidence::Declared, "7.0", QUIET, "0.0.."),
        ("both ends are open", &json!([null, null]), Evidence::Observed, "7.0", QUIET, ""),
    ] {
        let fact = Fact { value: range.clone(), evidence, source: "test".into() };
        let t = changed(|c| c.classes.get_mut("mathCHOP").unwrap().params.get_mut("gain").unwrap().range = Some(fact));
        let body = format!("(let [c (td/constantCHOP :id \"c\") m (td/mathCHOP :id \"m\" :inputs [c] :gain {x})] (outputs :m m))");
        let doc = json!([{"name": "c", "type": "constantCHOP"},
            {"name": "m", "type": "mathCHOP", "inputs": ["c"], "parameters": {"gain": x.parse::<f64>().unwrap()}}]);
        agree(what, &want, compiler(&t, &body), document(&t, doc));
        let text = tdl::show::show(&t, &["mathCHOP".into()], false).0;
        let line = text.lines().find(|l| l.split_whitespace().next() == Some("gain")).expect("gain is shown");
        assert_eq!(line.contains(".."), !shown.is_empty(), "{what}: {line}");
        assert!(line.contains(shown), "{what}: {line}");
    }
}

/// Counts that a running TouchDesigner told hold for a document as they hold for a program, also where no adapter describes the operator.
#[test]
fn numbers_of_wires_mean_the_same_everywhere() {
    let one = |evidence| Some(Fact { value: [1, 1], evidence, source: "TouchDesigner 2099.1 Windows".into() });
    let told = |evidence| changed(|c| c.classes.get_mut("waveCHOP").unwrap().inputs = one(evidence));
    let (here, elsewhere) = (told(Evidence::Observed), told(Evidence::Hint));
    let doubt = || Want::Taken { warns: Some("W312"), open: Some("2099.1") };
    for (what, t, wires, want) in [
        ("right", &here, 1, QUIET),
        ("too few", &here, 0, Want::Refused("E320")),
        ("too many", &here, 2, Want::Refused("E320")),
        ("too few in another build", &elsewhere, 0, doubt()),
        ("too many in another build", &elsewhere, 2, doubt()),
    ] {
        let inputs = vec!["c"; wires];
        let body =
            format!("(let [c (td/constantCHOP :id \"c\") w (td/waveCHOP :id \"w\" :inputs [{}])] (outputs :c c :w w))", inputs.join(" "));
        let doc = json!([{"name": "c", "type": "constantCHOP"}, {"name": "w", "type": "waveCHOP", "inputs": inputs}]);
        agree(what, &want, compiler(t, &body), document(t, doc));
    }
}

/// `check` took such a program, and its own document was refused.
#[test]
fn the_family_of_a_component_says_nothing_about_its_wires() {
    let t = target();
    for (what, source, into, want) in [
        ("component", "baseCOMP", "nullCHOP", Want::Taken { warns: Some("W312"), open: Some("the network in it decides") }),
        (
            "component with a panel",
            "containerCOMP",
            "levelTOP",
            Want::Taken { warns: Some("W312"), open: Some("the network in it decides") },
        ),
        ("same family", "constantCHOP", "nullCHOP", QUIET),
        ("another family", "constantCHOP", "nullTOP", Want::Refused("E320")),
    ] {
        let body = format!("(let [a (td/{source} :id \"a\") b (td/{into} :id \"b\" :inputs [a])] (outputs :b b))");
        let doc = json!([{"name": "a", "type": source}, {"name": "b", "type": into, "inputs": ["a"]}]);
        agree(what, &want, compiler(t, &body), document(t, doc));
    }
}

/// A chain of operators: `wires` sources of a class, then the one in question.
fn chain(source: &str, class: &str, wires: usize) -> (String, Value) {
    let names: Vec<String> = (0..wires).map(|i| format!("s{i}")).collect();
    let made: String = names.iter().map(|n| format!("{n} (td/{source} :id \"{n}\") ")).collect();
    let mut doc: Vec<Value> = names.iter().map(|n| json!({"name": n, "type": source})).collect();
    doc.push(json!({"name": "x", "type": class, "inputs": names}));
    (format!("(let [{made}x (td/{class} :id \"x\" :inputs [{}])] (outputs :x x))", names.join(" ")), json!(doc))
}

/// An adapter knows less about these operators than TouchDesigner: its models use fewer inputs, or need one. That is no reason to refuse a network.
#[test]
fn a_native_operator_takes_what_touchdesigner_told_and_not_what_a_model_uses() {
    let elsewhere = || Want::Taken { warns: Some("W312"), open: Some("that is known for") };
    for (class, source, fine, wrong) in [
        ("constantCHOP", "waveCHOP", vec![0, 1, 2], vec![3]),
        ("lagCHOP", "constantCHOP", vec![1, 2], vec![0, 3]),
        ("compositeTOP", "constantTOP", vec![0, 1, 2, 7], vec![]),
        ("mathCHOP", "constantCHOP", vec![1, 5], vec![0]),
        ("nullCHOP", "constantCHOP", vec![1], vec![0, 2]),
        ("crossTOP", "constantTOP", vec![2], vec![0, 1, 3]),
        ("boxSOP", "gridSOP", vec![0, 1], vec![2]),
        // Nobody wrote an adapter for this one.
        ("blurTOP", "constantTOP", vec![1], vec![0, 2]),
    ] {
        for (wires, good) in fine.into_iter().map(|n| (n, true)).chain(wrong.into_iter().map(|n| (n, false))) {
            let (body, doc) = chain(source, class, wires);
            let what = format!("{class} with {wires}");
            // Sources without an input are fine by themselves, so everything that is said here is about the operator.
            let here = if good { QUIET } else { Want::Refused("E320") };
            agree(&what, &here, compiler(measured(), &body), document(measured(), doc.clone()));
            // The same numbers, told by another build: a hint, whoever reviewed an adapter for this one.
            let there = if good { QUIET } else { elsewhere() };
            agree(&what, &there, compiler(target(), &body), document(target(), doc));
        }
    }
    // Families stay: TouchDesigner joins only operators of one kind.
    for t in [measured(), target()] {
        for (source, class) in [("constantTOP", "constantCHOP"), ("constantCHOP", "compositeTOP"), ("constantTOP", "lagCHOP")] {
            let (body, doc) = chain(source, class, 1);
            agree(class, &Want::Refused("E320"), compiler(t, &body), document(t, doc));
        }
    }
}

#[test]
fn outputs_follow_the_same_rule_and_a_component_has_those_of_its_contents() {
    let second = |source: &str| {
        let body = format!("(let [s (td/{source} :id \"s\")] (outputs :x (td/nullCHOP :id \"x\" :inputs [(port s 1)])))");
        (body, json!([{"name": "s", "type": source}, {"name": "x", "type": "nullCHOP", "inputs": [{"source": "s", "out": 1}]}]))
    };
    let open = |word| Want::Taken { warns: Some("W312"), open: Some(word) };
    let (body, doc) = second("constantCHOP");
    agree("told", &Want::Refused("E320"), compiler(measured(), &body), document(measured(), doc.clone()));
    agree("not told", &open("outputs of constantCHOP are not described"), compiler(target(), &body), document(target(), doc));
    // An adapter once said that these have one input and one output. Their network decides that.
    for t in [measured(), target()] {
        for class in ["buttonCOMP", "sliderCOMP"] {
            let (body, doc) = second(class);
            agree(class, &open("not described"), compiler(t, &body), document(t, doc));
            let (body, doc) = chain("constantCHOP", class, 3);
            assert!(compiler(t, &body).is_ok(), "{class}");
            assert!(document(t, doc).expect(class).join("\n").contains("the inputs of"), "{class}");
        }
    }
}

/// Passing a component on assumes nothing about its connectors. A wire from it does, wherever the wire is made.
#[test]
fn the_output_of_a_component_is_assumed_where_somebody_wires_it() {
    let codes = |functions: &str, body: &str| {
        let text = format!("(module t)\n{functions}\n(defpatch main []\n  (outputs :x {body}))");
        let (libs, budget) = (BTreeMap::new(), Budget::default());
        let job =
            tdl::compiler::Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: target(), budget, strict: false };
        ok(job.logical()).warnings.iter().map(|w| w.code.clone()).collect::<Vec<_>>()
    };
    for class in ["containerCOMP", "sliderCOMP"] {
        let c = format!("(td/{class} :id \"c\")");
        assert_eq!(codes("(defn f [[x COMP]] COMP x)", &format!("(f {c})")), [""; 0], "{class}");
        assert_eq!(codes("", &format!("(td/nullCHOP :id \"n\" :inputs [{c}])")), ["W312"], "{class}");
        assert_eq!(codes("(defn f [[x COMP]] CHOP (td/nullCHOP :id \"n\" :inputs [x]))", &format!("(f {c})")), ["W312"], "{class}");
    }
}

/// Nobody made these operators, because they use devices, and nobody asked their classes on this build. The adapter names the family of their input, so one wire is fine, and every further one is open.
#[test]
fn where_nobody_counted_only_further_wires_are_open() {
    // The other build said it itself, so there a wrong number is an error.
    assert!(["midiinCHOP", "oscoutCHOP"].iter().all(|n| measured().takes(n).is_some_and(|k| k.certain)));
    assert!(measured().catalog.classes["midiinCHOP"].observed.is_none());
    for t in [target()] {
        for (class, sure) in [("midiinCHOP", 0), ("oscoutCHOP", 1), ("sliderCOMP", 0)] {
            for wires in 0..3 {
                let (body, doc) = chain("constantCHOP", class, wires);
                let text = format!("(module t)\n(defpatch main []\n  {body})");
                let (libs, budget) = (BTreeMap::new(), Budget::default());
                let job =
                    tdl::compiler::Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: t, budget, strict: false };
                let open =
                    ok(job.logical()).certificate.unresolved.iter().any(|u| u.contains(&format!("the ports of {class} are unknown")));
                let read = document(t, doc).expect(class).iter().any(|u| u.contains(&format!("the inputs of {class} are not described")));
                assert_eq!((open, read), (wires > sure, wires > sure), "{class} with {wires}");
            }
        }
    }
}

/// Whoever adds or removes an adapter, with or without a model, changes no verdict about a network that TouchDesigner takes.
#[test]
fn a_semantic_model_restricts_no_native_network() {
    for t in [measured(), target()] {
        let (c, a) = t.clone().into_parts();
        let with = |edit: &dyn Fn(&mut tdl::schema::Adapters)| {
            let mut a = a.clone();
            edit(&mut a);
            ok(Target::new(c.clone(), a)).with_contracts(&ok(Contracts::parse(&read("schemas/contracts.json"))))
        };
        let without = with(&|a| a.classes.clear());
        // The narrowest model there is, on operators that have none.
        let modelled = with(&|a| {
            let identity = a.classes["nullCHOP"].clone();
            for (n, k) in &c.classes {
                let contract = tdl::schema::Contract { input_family: Some(k.family.clone()).filter(|f| f != "COMP"), ..identity.clone() };
                a.classes.entry(n.clone()).or_insert(contract);
            }
        });
        for (class, k) in c.classes.iter().filter(|(_, k)| k.family != "COMP") {
            let Some(source) = a.inputs.get(&k.family).map(|r| r.class.as_str()) else { continue };
            for wires in 0..4 {
                let (body, doc) = chain(source, class, wires);
                let plain = compiler(&without, &body);
                assert_eq!((compiler(t, &body), compiler(&modelled, &body)), (plain.clone(), plain.clone()), "{class} with {wires}");
                assert_eq!(document(t, doc.clone()).is_ok(), plain.is_ok(), "{class} with {wires}: document");
                assert_eq!(document(&modelled, doc).is_ok(), plain.is_ok(), "{class} with {wires}: document");
            }
        }
    }
}

/// What a model does not cover is said by the simulator, and only there. The optimizer leaves such operators as they are.
#[test]
fn the_simulator_says_what_its_models_do_not_cover() {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = tdl::lower::Policy { level: tdl::lower::Level::Native, rules: vec![], assets: &assets };
    let graph = |body: &str, level| {
        let text = format!("(module t)\n(defpatch main []\n  {body})");
        let (budget, t) = (Budget::default(), measured());
        let job = tdl::compiler::Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: t, budget, strict: false };
        ok(job.native_with(&policy, ROOT, &tdl::optimizer::Options { level, ..Default::default() }))
    };
    let two = "(let [a (td/constantCHOP :id \"a\" :const0value 1.0) b (td/constantCHOP :id \"b\" :const0value 2.0)] (outputs :x ";
    let lag = |wires: &str| format!("{two}(td/lagCHOP :id \"x\" :inputs [{wires}] :lag1 (seconds 0.0) :lag2 (seconds 0.0))))");
    for (what, body, modeled) in [
        ("one wire", lag("a"), true),
        ("the second input of a Lag", lag("a b"), false),
        ("only the second input", lag("(none) b"), false),
        ("a Constant with an input", format!("{two}(td/constantCHOP :id \"x\" :inputs [a] :const0value 3.0)))"), false),
        ("a Composite without an input", "(outputs :x (td/compositeTOP :id \"x\" :operand \"add\"))".into(), false),
    ] {
        let n = graph(&body, tdl::optimizer::OptLevel::O0);
        let said = tdl::native_sim::NativeSim::new(&n.graph, measured()).step(&BTreeMap::new(), 1.0 / 60.0)["main/x"].clone();
        assert_eq!(matches!(said, tdl::sim::Val::Lit(_)), modeled, "{what}: {said:?}");
        // The other source has no reader, so it is not all of the program.
        assert_eq!(tdl::sim::coverage(&n.logical.program, measured()) == "partial", modeled, "{what}");
        let nodes = |n: &tdl::compiler::Native| json!(n.graph.nodes.iter().find(|x| x.id == "main/x"));
        assert_eq!(nodes(&graph(&body, tdl::optimizer::OptLevel::O1)), nodes(&n), "{what}");
    }
}

/// A network that stands in TouchDesigner like this comes in whole, and its source compiles to the same wires.
#[test]
fn an_import_keeps_every_wire_that_touchdesigner_has() {
    use tdl::snapshot::{Object, Snapshot};
    let object = |name: &str, class: &str, inputs: &[&str]| Object {
        name: name.into(),
        class: class.into(),
        handle: Some(name.into()),
        defaults_observed: true,
        inputs: inputs.iter().map(|s| json!({"src": s, "out": 0})).collect(),
        ..Object::default()
    };
    let mut s = Snapshot::empty("/project1/x", "p1", "s1", "2025.33230");
    s.objects = vec![
        object("a", "waveCHOP", &[]),
        object("b", "constantCHOP", &["a", "a"]),
        object("lag", "lagCHOP", &["a", "b"]),
        object("empty", "compositeTOP", &[]),
    ];
    let i = ok(tdl::import::import(&s, "imported", "main", measured()));
    let body = &i.source;
    for want in [":inputs [a a]", ":inputs [a b]", "td/compositeTOP"] {
        assert!(body.contains(want), "{want} is missing in\n{body}\n{:#?}", i.report);
    }
    let libs = BTreeMap::new();
    let job = tdl::compiler::Job {
        file: "i.tdl",
        text: body,
        sources: &libs,
        patch: "main",
        target: measured(),
        budget: Budget::default(),
        strict: false,
    };
    let l = ok(job.logical());
    assert!(l.warnings.iter().all(|w| w.code != "W312"), "{:?}", l.warnings);
}
