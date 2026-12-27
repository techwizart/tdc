//! One fact, several consumers: the compiler, the strict check of documents and `schema show` ask `tdc-schema::resolve::values` and have to come to
//! the same decision. Where one of them only mentions what another keeps to itself, the table says so.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::expand::Budget;
use tdl::resolve::Contracts;
use tdl::schema::{Catalog, Evidence, Fact, Menu, Observed, Ports, Target};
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
        ("checked", &unit, Evidence::VerifiedContract, "7.0", Want::Refused("E313"), "0.0..1.0"),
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
    let least_one =
        Observed { inputs: Some([1, 1]), outputs: Some(1), content: None, hangs: false, added: vec![], left_out: 0, source: "test".into() };
    let here = changed(|c| c.classes.get_mut("waveCHOP").unwrap().observed = Some(least_one));
    let ports =
        json!({"format": Ports::FORMAT, "build": "2099.1", "platform": "Windows", "evidence": "test", "classes": {"waveCHOP": [1, 1]}});
    let elsewhere = changed(|_| ()).with_ports(ok(Ports::parse(&ports.to_string())));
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
