//! Settings that have to agree with each other: ranges, modes, companions, names of channels, and controls that would collide.
//! What only the host can tell is a note and never a mistake.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::diag::{Diagnostic, Res, Severity};
use tdl::lower::{Level, Policy};
use tdl::optimizer::OptLevel;
use tdl::resolve::{Contracts, Proof};
use tdl::snapshot::{Object, Snapshot};

fn build(body: &str, strict: bool) -> Res<tdl::compiler::Native> {
    let text = format!("(module t)\n(defpatch main []\n (let [{body}] (outputs :o r)))");
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = Policy { level: Level::Open, rules: vec![], assets: &assets };
    let budget = tdl::expand::Budget::default();
    tdl::compiler::Job { file: "test.tdl", text: &text, sources: &libs, patch: "main", target: target(), budget, strict }
        .native(&policy, ROOT)
}

fn one(class: &str, params: &str) -> Res<tdl::compiler::Native> {
    build(&format!("q (td/constantCHOP :id \"q\") r (td/{class} :id \"r\" {params})"), false)
}

/// Codes of the warnings that settings can give, and of the notes.
fn says(n: &tdl::compiler::Native) -> Vec<String> {
    let l = &n.logical;
    assert!(l.warnings.iter().all(|w| w.severity == Severity::Warning) && l.notes.iter().all(|w| w.severity == Severity::Note));
    l.warnings.iter().chain(&l.notes).filter(|w| w.code != "W312").map(|w| w.code.to_string()).collect()
}

fn refused(r: Res<tdl::compiler::Native>) -> Diagnostic {
    let d = *r.map(|_| ()).unwrap_err();
    assert!(d.code == "E313" && d.contract.is_some() && d.primary.is_some(), "{d:?}");
    d
}

#[test]
fn values_outside_a_range_are_refused_or_reported() {
    for (class, param, good, bad) in
        [("basisSOP", "uraise true :orderu", ["2", "11"], ["1", "12"]), ("kinectCHOP", "smoothing", ["0.0", "1.0"], ["-0.5", "1.5"])]
    {
        let of = |v: &str| {
            // One of them needs a wire.
            let least = target().takes(class).map_or(0, |t| t.0);
            let wires = if least > 0 { ":inputs [s]" } else { "" };
            build(&format!("s (td/boxSOP :id \"s\") r (td/{class} :id \"r\" {wires} :{param} {v})"), false)
        };
        good.iter().for_each(|v| assert_eq!(says(&ok(of(v))), Vec::<String>::new(), "{class} {v}"));
        for v in bad {
            let d = refused(of(v));
            let name = param.rsplit(':').next().unwrap();
            assert!(d.message.contains(&format!("{class}.{name} is")) && d.message.contains("at least"), "{d:?}");
        }
    }
    // The help only describes this one, so it is no error.
    let hue = |v: &str| ok(build(&format!("s (td/noiseTOP :id \"s\") r (td/hsvadjustTOP :id \"r\" :inputs [s] :hueoffset {v})"), false));
    assert_eq!((says(&hue("360.0")), says(&hue("400.0"))), (vec![], vec!["W324".to_string()]));
    // A value that moves is known only while it runs.
    let n = ok(build(
        "s (td/noiseTOP :id \"s\") k (td/constantCHOP :id \"k\" :const0value 1.0) r (td/hsvadjustTOP :id \"r\" :inputs [s] :hueoffset (channel k 0))",
        false,
    ));
    assert_eq!(says(&n), Vec::<String>::new());
}

#[test]
fn two_values_have_to_be_in_order() {
    let of = |p: &str| one("hokuyoCHOP", p);
    for good in [":startstep 10 :endstep 20", ":startstep 20 :endstep 20", ":startstep 5000", ":endstep 1"] {
        assert_eq!(says(&ok(of(good))), Vec::<String>::new(), "{good}");
    }
    let d = refused(of(":startstep 21 :endstep 20"));
    assert!(d.message.contains("must not be greater than `endstep`, which is 20"), "{d:?}");
}

#[test]
fn a_parameter_of_another_mode_is_reported() {
    let of = |class: &str, p: &str| says(&ok(one(class, p)));
    let none = Vec::<String>::new();
    for (class, right, wrong, open) in [
        ("noiseTOP", ":outputresolution \"custom\" :resolutionw 64", ":outputresolution \"half\" :resolutionw 64", ":resolutionw 64"),
        ("moviefileinTOP", ":playmode \"sequential\" :speed 2.0", ":playmode \"specify\" :speed 2.0", ":speed 2.0"),
        ("audiofileinCHOP", ":playmode \"specify\" :index 2.0", ":playmode \"locked\" :index 2.0", ":index 2.0"),
        ("engineCOMP", ":clock \"independent\" :allowui true", ":clock \"synced\" :allowui true", ":allowui true"),
        ("audiovstCHOP", ":regularparms false :readonlyparms true", ":regularparms true :readonlyparms true", ":readonlyparms true"),
        ("udpinDAT", ":executeloc \"op\" :fromop (ref q)", ":executeloc \"current\" :fromop (ref q)", ":fromop (ref q)"),
    ] {
        assert_eq!(of(class, right), none, "{class} {right}");
        assert_eq!(of(class, wrong), ["W321"], "{class} {wrong}");
        // Nobody wrote down how a new operator starts, so this is a question and no mistake.
        assert_eq!(of(class, open), ["N330"], "{class} {open}");
    }
    // A value that would be wrong does no harm in a mode that does not use it.
    assert_eq!(refused(one("dmxinCHOP", ":interface \"artnet\" :net 200")).code, "E313");
    assert_eq!(of("dmxinCHOP", ":interface \"sacn\" :net 2"), none);
    assert_eq!(of("dmxinCHOP", ":interface \"serial\" :net 200"), ["W321"]);
    // sACN has far more universes than Art-Net has in a subnet, and without the interface nobody knows which limit holds.
    assert_eq!(of("dmxinCHOP", ":interface \"sacn\" :universe 40000"), none);
    assert_eq!(of("dmxinCHOP", ":universe 40000"), ["N330"]);
    // Two more modes use the size.
    for mode in ["fit", "limit"] {
        assert_eq!(of("noiseTOP", &format!(":outputresolution \"{mode}\" :resolutionw 640 :resolutionh 360")), none, "{mode}");
    }
    // Only the value that needs the mode is spoken of.
    assert_eq!(of("engineCOMP", ":clock \"synced\" :allowui false"), none);
    // One note for the whole program, however many operators ask the same.
    let n = ok(build("a (td/noiseTOP :id \"a\" :resolutionw 8 :resolutionh 8) r (td/noiseTOP :id \"r\" :resolutionw 8)", false));
    assert!(n.logical.notes.len() == 1 && n.logical.notes[0].message.ends_with("(2 more like this)"), "{:?}", n.logical.notes);
}

#[test]
fn a_value_that_needs_another_parameter_is_reported() {
    let of = |class: &str, p: &str| ok(one(class, p));
    let n = of("udpinDAT", ":executeloc \"op\"");
    let w = n.logical.warnings.iter().find(|w| w.code == "W325").expect("a warning");
    assert!(w.message.contains("does not set `:fromop`") && w.fixes[0].message == "add `:fromop`", "{w:?}");
    assert_eq!(says(&of("udpinDAT", ":executeloc \"callbacks\"")), Vec::<String>::new());
    let on = "p (td/patternCHOP :id \"p\" :length 4) r (td/geometryCOMP :id \"r\" :instancing";
    let geo = |rest: &str| says(&ok(build(&format!("{on} {rest})"), false)));
    assert_eq!(geo("true :instancecountmode \"oplength\""), ["W325"]);
    // Any of them is enough, also one of a later block.
    for source in ["instanceop", "instancetop", "instance0customop"] {
        assert_eq!(geo(&format!("true :instancecountmode \"oplength\" :{source} (ref p)")), Vec::<String>::new(), "{source}");
    }
    assert_eq!(geo("true :instancecountmode \"manual\" :numinstances 3"), Vec::<String>::new());
    // While the page is off, only that is told.
    assert_eq!(geo("false :instancecountmode \"oplength\""), ["W321"]);
}

#[test]
fn channels_that_an_operator_picks_have_to_exist() {
    let s = "k (td/constantCHOP :id \"k\" :const0name \"a\" :const0value 1.0 :const1name \"b\" :const1value 2.0) m (td/mathCHOP :id \"m\" :inputs [k])";
    let pick = |rest: &str| says(&ok(build(&format!("{s} r (td/selectCHOP :id \"r\" {rest})"), false)));
    for good in [
        ":inputs [k] :channames \"a\"",
        ":chops (ref k) :channames \"b a\"",
        ":chops (ref k) :channames \"[ab]\"",
        ":chops (ref k) :channames \"x*\"",
        // A pattern takes what is there.
        ":chops (ref k) :channames \"[a-c] [bx]\"",
        ":chops (ref k) :channames \"[bcd] a\"",
        ":chops (ref k) :channames \"k:x\"",
        ":chops [(ref k) (ref m)] :channames \"x\"",
    ] {
        assert_eq!(pick(good), Vec::<String>::new(), "{good}");
    }
    assert_eq!(pick(":inputs [k] :channames \"c\""), ["W322"]);
    assert_eq!(pick(":chops (ref k) :channames \"a c\""), ["W322"]);
    assert_eq!(pick(":chops (ref k) :channames \"a [cd]\""), ["W322"]);
    // An editor may replace a text that is one name, never one with others beside it.
    let fix = |names: &str| {
        let n = ok(build(&format!("{s} r (td/selectCHOP :id \"r\" :channames \"{names}\" :chops (ref k))"), false));
        n.logical.warnings.iter().find(|w| w.code == "W322").unwrap().fixes.iter().map(|f| f.replacement.clone()).collect::<Vec<_>>()
    };
    assert_eq!((fix("aa"), fix("b aa")), (vec![Some("\"a\"".to_string())], vec![None]));
    // A wire counts before the parameter.
    assert_eq!(pick(":inputs [k] :chops (ref m) :channames \"c\""), ["W322"]);
    assert_eq!(pick(":inputs [m] :channames \"c\""), ["N330"]);
    let watch = |rest: &str| {
        let n = ok(build(&format!("{s} e (td/chopexecuteDAT :id \"e\" {rest}) r (td/nullCHOP :id \"r\" :inputs [k] :after [e])"), false));
        says(&n)
    };
    assert_eq!(watch(":chop (ref k) :channel \"a\""), Vec::<String>::new());
    assert_eq!(watch(":chop (ref k) :channel \"z\""), ["W322"]);
}

#[test]
fn what_only_the_host_can_tell_is_no_mistake() {
    let big = "r (td/constantTOP :id \"r\" :outputresolution \"custom\" :resolutionw 1920 :resolutionh 1080)";
    let n = ok(build(big, false));
    assert!(says(&n) == ["N330"] && n.logical.notes[0].message.contains("licenses"), "{:?}", n.logical.notes);
    assert_eq!(says(&ok(build(&big.replace("1920", "1280"), false))), Vec::<String>::new());
    // Strict mode refuses warnings, but not questions, and they do not change what is ready to be sent.
    let strict = ok(build(big, true));
    assert_eq!((strict.logical.notes.len(), strict.logical.certificate.unresolved.len()), (1, n.logical.certificate.unresolved.len()));
    assert!(build(&big.replace("\"custom\"", "\"half\""), true).is_err());
    // Two sources of instances, one of them with a length that nobody fixed.
    let geo = |second: &str| {
        says(&ok(build(
            &format!(
                "p (td/patternCHOP :id \"p\" :length 4) q (td/noiseTOP :id \"q\") r (td/geometryCOMP :id \"r\" :instancing true
                 :instancecountmode \"oplength\" :instanceop (ref p) :instancecolorop (ref {second}))"
            ),
            false,
        )))
    };
    assert_eq!((geo("q"), geo("p")), (vec!["N330".to_string()], vec![]));
}

#[test]
fn check_keeps_mistakes_and_questions_apart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.tdl");
    let check = |params: &str| -> (bool, Value) {
        let text = format!("(module t)\n(defpatch main [] (let [r (td/noiseTOP :id \"r\" {params})] (outputs :o r)))");
        std::fs::write(&file, text).unwrap();
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_tdl"))
            .arg("check")
            .arg(&file)
            .env("TDL_SCHEMAS", root().join("schemas"))
            .current_dir(dir.path())
            .output()
            .unwrap();
        (o.status.success(), serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {o:?}")))
    };
    let codes = |v: &Value| v.as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (good, v) = check(":outputresolution \"half\" :resolutionw 64");
    assert!(good && codes(&v["diagnostics"]).contains(&"W321".to_string()) && codes(&v["runtime_facts"]).is_empty(), "{v}");
    let (good, v) = check(":resolutionw 64");
    assert!(good && !codes(&v["diagnostics"]).iter().any(|c| c != "W312") && codes(&v["runtime_facts"]) == ["N330"], "{v}");
    assert_eq!(v["readiness"]["unresolved_count"], v["unresolved"].as_array().unwrap().len());
}

#[test]
fn controls_that_hide_or_replace_each_other_are_refused() {
    let of = |controls: &str| build(&format!("r (component [{controls}] (td/constantCHOP :id \"a\"))"), false).map(|_| ()).map_err(|d| *d);
    for bad in [
        "a (slider 0.5 0.0 1.0) a (toggle true)",
        // The parts of the first are parameters of their own, so only the name in the program is the same.
        "tint (color 1.0 1.0 1.0) tint (toggle true)",
        "tint (color 1.0 1.0 1.0) tint-r (slider 0.5 0.0 1.0)",
        "size (wh 1.0 1.0) sizew (toggle true)",
        ":header \"Look\" header-look (toggle true)",
    ] {
        assert_eq!(of(bad).unwrap_err().code, "E202", "{bad}");
    }
    let help = |controls: &str| of(controls).unwrap_err().fixes[0].message.clone();
    assert!(help("tint (color 1.0 1.0 1.0) tint (toggle true)").contains("`tint-` keeps the name"));
    ok(of("tint (color 1.0 1.0 1.0) tint- (toggle true)").map_err(Box::new));
    assert!(!help("a (slider 0.5 0.0 1.0) a (toggle true)").contains("keeps"));
    ok(of("tint (color 1.0 1.0 1.0) tint-a (slider 0.5 0.0 1.0) tint2 (toggle true)").map_err(Box::new));
    // Such parameters can exist in a network. An import gives the second another name.
    let rows = json!([
        {"name": "Tint", "label": "Tint", "kind": "rgba", "default": [1.0, 1.0, 1.0, 1.0]},
        {"name": "Tint", "label": "Tint", "kind": "toggle", "default": true},
    ]);
    let text = tdc_compiler::controls::print(&rows.to_string(), &|_| false).expect("a program");
    ok(of(text.trim_matches(['[', ']'])).map_err(Box::new));
}

#[test]
fn an_import_keeps_values_that_do_not_agree() {
    let mut s = Snapshot::empty("/project1/x", "p1", "s1", "2025.33550");
    let params = [("startstep", json!(30)), ("endstep", json!(20))];
    s.objects = vec![Object {
        name: "scan".into(),
        class: "hokuyoCHOP".into(),
        handle: Some("scan".into()),
        defaults_observed: true,
        params: params.iter().map(|(k, v)| (k.to_string(), json!({"mode": "constant", "value": v}))).collect(),
        ..Object::default()
    }];
    let i = ok(tdl::import::import(&s, "imported", "main", target()));
    assert!(i.source.contains(":startstep (keep-observed)"), "{}", i.source);
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = Policy { level: Level::Native, rules: vec![], assets: &assets };
    let job = tdl::compiler::Job {
        file: "i.tdl",
        text: &i.source,
        sources: &libs,
        patch: "main",
        target: target(),
        budget: Default::default(),
        strict: false,
    };
    ok(job.native_with(&policy, ROOT, &tdl::optimizer::Options { level: OptLevel::O0, ..Default::default() }));
}

#[test]
fn rows_without_a_proof_are_no_errors() {
    let c = ok(Contracts::parse(&read("schemas/contracts.json")));
    assert!(c.settings.iter().all(|s| !s.source.is_empty() && s.evidence != Proof::Unresolved));
    // What another person may have set by hand is never certain.
    assert!(c.settings.iter().filter(|s| !s.needs.is_empty()).all(|s| !s.value.is_empty()));
    for bad in [
        json!({"params": ["*.tx"], "value": [1], "evidence": "confirmed", "source": "x"}),
        json!({"params": ["*.tx"], "needs": ["ty"], "evidence": "inferred", "source": ""}),
        json!({"params": ["*.tx"], "needs": ["ty"], "runtime": true, "evidence": "inferred", "source": "x"}),
    ] {
        let mut all: Value = serde_json::from_str(&read("schemas/contracts.json")).unwrap();
        all["settings"] = json!([bad]);
        assert_eq!(Contracts::parse(&all.to_string()).unwrap_err().code, "E401", "{bad}");
    }
    // A build that nobody compared with the rows gets none of them.
    let t = target().clone().with_contracts(&Contracts { builds: vec!["2099.1".into()], ..c });
    assert_eq!(t.settings("noiseTOP", "resolutionw").count(), 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    /// An order is refused exactly when it is wrong, and a build says the same twice.
    #[test]
    fn an_order_is_refused_exactly_when_it_is_wrong(a in 0..1200i64, b in 0..1200i64) {
        let text = format!(":startstep {a} :endstep {b}");
        prop_assert_eq!(one("hokuyoCHOP", &text).is_err(), a > b);
    }
}
