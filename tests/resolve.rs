//! What reference parameters take: the declarations of the catalog, the reviewed corrections and the report about both.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tdl::diag::{Diagnostic, Res};
use tdl::registry::Registry;
use tdl::resolve::{Contracts, Fit, Proof};
use tdl::schema::{Catalog, ParKind, Target};
use tdl::snapshot::{Object, Snapshot};

const FILE: &str = "schemas/contracts.json";

fn contracts() -> Contracts {
    ok(Contracts::parse(&read(FILE)))
}

fn plain() -> Target {
    let (c, a) = target().clone().into_parts();
    ok(Target::new(c, a))
}

/// Everything that a rule may name: classes, families and the abstract classes between them.
fn kinds(c: &Catalog) -> BTreeSet<&str> {
    c.classes.iter().flat_map(|(n, k)| [n.as_str(), k.family.as_str(), k.parent.as_str()]).chain(["OP"]).collect()
}

/// Two operators, the second of which refers to the first.
fn refers(source: &str, class: &str, param: &str) -> Res<Vec<Diagnostic>> {
    let text = format!(
        "(module t)\n(defpatch main []\n  (let [a (td/{source} :id \"a\")\n        b (td/{class} :id \"b\" :{param} (ref a))]\n    (outputs :b b)))"
    );
    compile_with(&text, &Default::default(), "main").map(|r| r.1)
}

#[test]
fn every_correction_names_real_things() {
    let r = ok(Registry::open(&root().join("schemas")));
    let c = contracts();
    for key in ok(r.keys()) {
        let cat = ok(r.catalog(Some(&key)));
        assert!(c.builds.contains(&cat.build), "nobody reviewed the corrections for {key}");
        let kinds = kinds(&cat);
        let mut seen = BTreeSet::new();
        for x in &c.references {
            for k in x.accepts.iter().chain(&x.refuses) {
                assert!(kinds.contains(k.as_str()), "{key}: {k}");
            }
            for p in &x.params {
                let (class, name) = p.split_once('.').unwrap();
                let hits: Vec<_> =
                    cat.classes.iter().filter(|(n, k)| (class == "*" || class == *n) && k.params.contains_key(name)).map(|r| r.0).collect();
                assert!(!hits.is_empty(), "{key}: {p} names nothing");
                for h in hits {
                    assert!(cat.reference(&cat.classes[h].params[name]).is_some(), "{key}: {h}.{name} is no reference");
                    assert!(seen.insert((h.clone(), name.to_string())), "{key}: {h}.{name} has two corrections");
                }
            }
        }
        let styles: BTreeSet<_> = cat.classes.values().flat_map(|k| k.params.values()).filter_map(|p| p.style.as_deref()).collect();
        assert!(c.styles.iter().all(|s| styles.contains(s.declared.as_str())), "{key}");
    }
}

#[test]
fn every_class_of_component_is_reviewed() {
    let c = contracts();
    for key in ok(ok(Registry::open(&root().join("schemas"))).keys()) {
        let cat = ok(ok(Registry::open(&root().join("schemas"))).catalog(Some(&key)));
        let mut seen = BTreeSet::new();
        for n in c.components.iter().flat_map(|k| &k.classes) {
            assert!(cat.classes.get(n).is_some_and(|k| k.family == "COMP"), "{key}: {n}");
            assert!(seen.insert(n), "{n} is listed twice");
        }
        // What is left out is allowed with a warning.
        let open: Vec<&String> = cat.classes.iter().filter(|(n, k)| k.family == "COMP" && !seen.contains(n)).map(|x| x.0).collect();
        assert_eq!(open, ["graphCOMP", "networkCOMP"], "{key}");
    }
}

#[test]
fn every_flag_names_real_classes() {
    let c = contracts();
    assert!(c.flags.len() >= 6);
    for key in ok(ok(Registry::open(&root().join("schemas"))).keys()) {
        let cat = ok(ok(Registry::open(&root().join("schemas"))).catalog(Some(&key)));
        let kinds = kinds(&cat);
        for f in &c.flags {
            assert!(f.accepts.iter().chain(&f.likely).all(|k| kinds.contains(k.as_str())), "{key}: {f:?}");
            // `:pars` is not needed for any of them, and no parameter hides behind the word itself.
            assert!(!cat.classes.values().any(|k| k.params.contains_key("flags") || k.params.contains_key("initial")));
        }
        for k in c.components.iter().filter(|k| !k.draws.is_empty()) {
            assert!(k.draws.iter().all(|d| kinds.contains(d.as_str())), "{key}");
        }
    }
    // Nobody looked at another build, so a flag that this one lacks is a question there.
    let mut other = contracts();
    other.builds = vec!["2024.1".into()];
    let t = plain().with_contracts(&other);
    let render = t.flags().iter().find(|f| f.name == "render").unwrap();
    assert_eq!((t.has_flag("nullTOP", render), target().has_flag("nullTOP", render)), (Fit::Open, Fit::No));
}

#[test]
fn only_a_correction_changes_what_a_reference_takes() {
    let (t, bare) = (target(), plain());
    let mut corrected = 0;
    for (n, k) in &t.catalog.classes {
        for (p, x) in &k.params {
            let declared = t.catalog.reference(x);
            assert_eq!(t.reference(n, p).map(|r| r.declared), declared.map(String::from));
            assert_eq!(bare.kind(n, p), t.catalog.kind(x), "{n}.{p}");
            let Some(r) = t.reference(n, p) else {
                assert_eq!(t.kind(n, p), t.catalog.kind(x), "{n}.{p}");
                continue;
            };
            if r.evidence == Proof::Unresolved {
                assert_eq!((r.accepts, r.refuses.len()), (vec![r.declared], 0), "{n}.{p}");
            } else {
                corrected += 1;
                assert!(!r.source.is_empty());
            }
        }
    }
    assert!(corrected > 100);
}

#[test]
fn instances_take_data_from_every_family_that_has_it() {
    for class in ["geometryCOMP", "geotextCOMP"] {
        for p in ["instanceop", "instancetop", "instancecolorop", "instance0customop", "instance3customop"] {
            for source in ["noiseCHOP", "tableDAT", "gridSOP", "noiseTOP", "gridPOP"] {
                let w = ok(refers(source, class, p));
                assert!(!w.iter().any(|d| d.message.contains(p)), "{w:?}");
            }
            for source in ["phongMAT", "baseCOMP"] {
                let d = refers(source, class, p).unwrap_err();
                assert_eq!(d.code, "E210");
                let shown = serde_json::to_string(&d).unwrap();
                assert!(
                    shown.contains("CHOP | DAT | POP | SOP | TOP") && shown.contains("any type of OP") && shown.contains("ParSOP"),
                    "{shown}"
                );
            }
        }
    }
    // The declaration alone still refuses them, so nothing became weaker elsewhere.
    assert_eq!(plain().fit("geometryCOMP", "instanceop", "noiseCHOP"), Fit::No);
    assert_eq!(code(refers("noiseCHOP", "geometryCOMP", "pathop")), "E210");
    assert_eq!(code(refers("noiseTOP", "geometryCOMP", "material")), "E210");
}

#[test]
fn a_reference_may_be_narrower_than_its_declaration() {
    for (source, param) in [
        ("geometryCOMP", "camera"),
        ("lightCOMP", "camera"),
        ("cameraCOMP", "lights"),
        ("geometryCOMP", "lights"),
        ("cameraCOMP", "geometry"),
        ("camerablendCOMP", "geometry"),
        ("lightCOMP", "geometry"),
    ] {
        assert_eq!(code(refers(source, "renderTOP", param)), "E210", "{param} {source}");
        assert!(refers("containerCOMP", "renderTOP", param).is_err());
    }
    for (source, param) in [
        ("cameraCOMP", "camera"),
        ("camerablendCOMP", "camera"),
        ("lightCOMP", "lights"),
        ("ambientlightCOMP", "lights"),
        ("environmentlightCOMP", "lights"),
        ("geometryCOMP", "geometry"),
        ("fbxCOMP", "geometry"),
    ] {
        let w = ok(refers(source, "renderTOP", param));
        assert!(!w.iter().any(|d| d.message.contains("is not known")), "{param} {source}: {w:?}");
    }
    // Allowed by the declaration and not known to be wrong: a warning, never an error.
    let w = ok(refers("boneCOMP", "renderTOP", "geometry"));
    let d = w.iter().find(|d| d.message.contains("whether it takes boneCOMP is not known")).expect("a warning");
    assert!(d.code == "W312" && d.contract.as_ref().is_some_and(|c| c.to_string().contains("Render TOP")));
}

#[test]
fn a_picked_operator_fits_what_the_knob_offers() {
    let picks = |what: &str, class: &str, param: &str| {
        compile(&format!(
            "(module t)\n(defpatch main []\n  (component [x (pick {what})]\n    (let [a (td/{class} :id \"a\" :{param} x)] (outputs :a a))))"
        ))
        .map(|_| ())
    };
    ok(picks("Object", "renderTOP", "camera"));
    ok(picks("Object", "geometryCOMP", "lookat"));
    ok(picks("PanelCOMP", "panelCHOP", "component"));
    ok(picks("TOPMulti", "selectTOP", "top"));
    ok(picks("DAT", "geometryCOMP", "instanceop"));
    assert_eq!(code(picks("MAT", "geometryCOMP", "instanceop")), "E210");
}

#[test]
fn the_report_accounts_for_every_discrepancy() {
    let t = target();
    let v = t.conflicts(false);
    let n = |k: &str| v["resolutions"][k].as_u64().unwrap();
    assert_eq!(v["discrepancies"].as_u64().unwrap(), n("normalized") + n("confirmed") + n("inferred") + n("unresolved"));
    let listed: usize = v["unresolved"].as_array().unwrap().iter().map(|g| g["parameters"].as_array().unwrap().len()).sum();
    assert_eq!(listed as u64, n("unresolved"));
    let all = t.conflicts(true);
    let rows = all["parameters"].as_array().unwrap();
    assert_eq!(rows.len() as u64, v["discrepancies"].as_u64().unwrap() + n("corrected"));
    let of = |c: &str, p: &str| rows.iter().find(|r| r["class"] == c && r["param"] == p).unwrap().clone();
    let r = of("geometryCOMP", "instanceop");
    assert_eq!((&r["resolution"], &r["conflict"]), (&json!("inferred"), &json!("declared style SOP, parameter help says OP")));
    assert_eq!(of("geometryCOMP", "instancetop")["resolution"], "confirmed");
    assert_eq!(of("bulletsolverCHOP", "linvel")["resolution"], "normalized");
    assert_eq!(of("glslmultiTOP", "const0value")["resolution"], "inferred");
    assert_eq!(of("renderTOP", "camera")["resolution"], "corrected");
    assert_eq!(of("timecodeCHOP", "dropframe")["resolution"], "unresolved");
    assert_eq!(of("trigPOP", "operation")["resolution"], "normalized");
    assert_eq!(of("mathmixPOP", "comb0oper")["resolution"], "unresolved");
    // Without the corrections every discrepancy is open and nothing is hidden. Only lists that were read completely need no correction.
    let bare = plain().conflicts(false);
    let read = plain().findings().iter().filter(|f| f.why == "every item is known").count() as u64;
    assert_eq!(bare["resolutions"]["unresolved"].as_u64().unwrap() + read, bare["discrepancies"].as_u64().unwrap());
    assert_eq!(bare["resolutions"]["normalized"], json!(read));
}

#[test]
fn corrections_belong_to_builds_and_leave_the_fingerprint_alone() {
    assert_eq!(plain().fingerprint(), target().fingerprint());
    let mut other = contracts();
    other.builds = vec!["2024.1".into()];
    let t = plain().with_contracts(&other);
    assert_eq!(t.kind("geometryCOMP", "instanceop"), ParKind::Ref(vec!["SOP".into()]));
    // There a correction is a doubt in both directions, and the target says that nobody reviewed it.
    let fit = |t: &Target, p: &str, source: &str| t.fit(p.split('.').next().unwrap(), p.split('.').nth(1).unwrap(), source);
    for (p, source, here, there) in [
        ("geometryCOMP.instanceop", "noiseCHOP", Fit::Yes, Fit::Open),
        ("geometryCOMP.instanceop", "gridSOP", Fit::Yes, Fit::Yes),
        ("geometryCOMP.instanceop", "phongMAT", Fit::No, Fit::No),
        ("renderTOP.camera", "geometryCOMP", Fit::No, Fit::Open),
        ("geometryCOMP.pathop", "noiseCHOP", Fit::No, Fit::No),
    ] {
        assert_eq!((fit(target(), p, source), fit(&t, p, source)), (here, there), "{p} {source}");
    }
    assert!(t.gaps().iter().any(|g| g.contains("2024.1") && g.contains("2025.33550")) && target().gaps().is_empty(), "{:?}", t.gaps());
    type Edit = fn(&mut Value);
    let edits: [(&str, Edit); 6] = [
        ("format", |v| v["format"] = json!("x")),
        ("unknown field", |v| v["references"][0]["accept"] = json!(["CHOP"])),
        ("no list", |v| v["references"][0]["accepts"] = json!([])),
        ("no source", |v| v["references"][0]["source"] = json!("")),
        ("no evidence", |v| v["references"][0]["evidence"] = json!("unresolved")),
        ("no parameter", |v| v["references"][0]["params"] = json!(["geometryCOMP"])),
    ];
    for (what, edit) in edits {
        let mut v: Value = serde_json::from_str(&read(FILE)).unwrap();
        edit(&mut v);
        assert_eq!(code(Contracts::parse(&v.to_string())), "E401", "{what}");
    }
}

#[test]
fn reserved_names_say_how_to_reach_the_parameter() {
    let one = |args: &str| patch("", &format!("(let [a (td/midiinCHOP {args})] (outputs :a a))"));
    let d = one(":id 7").map(|_| ()).unwrap_err();
    assert_eq!(d.code, "E210");
    assert!(d.fixes.iter().any(|f| f.message.contains("`:pars {:id VALUE}`")), "{d:?}");
    ok(one(":id \"keys\" :pars {:id \"7\"}"));
    // A class without such a parameter gets no misleading advice.
    let d = patch("", "(let [a (td/nullCHOP :id 7)] (outputs :a a))").map(|_| ()).unwrap_err();
    assert!(!format!("{d:?}").contains(":pars"), "{d:?}");
    let d = patch("", "(let [a (td/nullCHOP :id \"a\" :pars {:inputs \"b\"})] (outputs :a a))").map(|_| ()).unwrap_err();
    assert!(d.code == "E302" && d.fixes[0].message.contains("outside `:pars`"), "{d:?}");
}

#[test]
fn an_imported_network_keeps_its_instance_sources() {
    let object = |n: &str, c: &str, params: &[(&str, &str)]| Object {
        name: n.into(),
        class: c.into(),
        handle: Some(n.into()),
        defaults_observed: true,
        params: params.iter().map(|(k, v)| (k.to_string(), json!({"mode": "constant", "value": v}))).collect(),
        ..Object::default()
    };
    let mut s = Snapshot::empty("/project1/x", "p1", "s1", "2025.33550");
    s.objects = vec![
        object("cam", "cameraCOMP", &[]),
        object("dots", "geometryCOMP", &[("instanceop", "where"), ("instancecolorop", "tint")]),
        object("odd", "renderTOP", &[("camera", "dots")]),
        object("tint", "noiseTOP", &[]),
        object("where", "noiseCHOP", &[]),
    ];
    let i = ok(tdl::import::import(&s, "imported", "main", target()));
    assert!(i.source.contains(":instancecolorop (ref tint) :instanceop (ref where)"), "{}", i.source);
    // What contradicts the contract is kept as observed, not dropped.
    assert!(i.source.contains(":camera (keep-observed)"), "{}", i.source);
    ok(compile(&i.source));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]
    /// The declaration decides unless a correction exists, and a correction never leaves a source without a clear answer.
    #[test]
    fn fits_follow_the_declaration_or_a_correction(a in any::<prop::sample::Index>(), b in any::<prop::sample::Index>()) {
        let t = target();
        let all: Vec<(&String, &String)> = t.catalog.classes.iter()
            .flat_map(|(n, k)| k.params.iter().filter(|(_, x)| t.catalog.reference(x).is_some()).map(move |(p, _)| (n, p))).collect();
        let names: Vec<&String> = t.catalog.classes.keys().collect();
        let ((class, param), source) = (all[a.index(all.len())], names[b.index(names.len())]);
        let r = t.reference(class, param).unwrap();
        let declared = t.catalog.is_a(source, &r.declared);
        let fit = t.fit(class, param, source);
        match r.evidence {
            Proof::Unresolved => prop_assert_eq!(fit == Fit::Yes, declared),
            Proof::Confirmed | Proof::Inferred => {
                let listed = r.accepts.iter().any(|w| t.catalog.is_a(source, w)) && !r.refuses.iter().any(|w| t.catalog.is_a(source, w));
                prop_assert_eq!(fit == Fit::Yes, listed);
                // Outside both lists an operator is refused.
                prop_assert!(declared || listed || fit == Fit::No);
                prop_assert!(fit != Fit::Open || declared);
            }
        }
        prop_assert_eq!(plain_fit(class, param, source), if declared { Fit::Yes } else { Fit::No });
    }
}

fn plain_fit(class: &str, param: &str, source: &str) -> Fit {
    static T: std::sync::OnceLock<Target> = std::sync::OnceLock::new();
    T.get_or_init(plain).fit(class, param, source)
}

#[test]
fn rules_about_wires_and_contents_name_real_things() {
    let c = contracts();
    let r = ok(Registry::open(&root().join("schemas")));
    for key in ok(r.keys()) {
        let cat = ok(r.catalog(Some(&key)));
        let kinds = kinds(&cat);
        assert!(c.hierarchy.iter().flat_map(|h| &h.classes).all(|k| kinds.contains(k.as_str())), "{key}");
        for d in &c.delays {
            assert!(d.wires || !d.params.is_empty());
            for class in &d.classes {
                let k = &cat.classes[class];
                assert!(d.params.iter().all(|p| cat.reference(&k.params[p]).is_some()), "{key}: {class}");
            }
        }
        // Whoever has the button for the editor holds a text of its own, and nobody else does.
        let written: BTreeSet<&String> = c.texts.iter().flat_map(|t| &t.classes).collect();
        let editable = cat.classes.iter().filter(|(_, k)| k.family == "DAT" && k.params.contains_key("edit"));
        assert_eq!(written, editable.map(|k| k.0).collect(), "{key}");
    }
    // The bridge has a list of its own.
    let own: Vec<&String> = c.delays.iter().filter(|d| d.wires).flat_map(|d| &d.classes).collect();
    let line = read("bridge/rules.py").lines().find(|l| l.starts_with("DELAYS = ")).map(String::from).unwrap();
    assert_eq!(line.matches('"').count(), 2 * own.len());
    assert!(own.iter().all(|c| line.contains(&format!("\"{c}\""))), "{line}");
}
