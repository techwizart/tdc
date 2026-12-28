//! The reviewed corrections in `schemas/contracts.json` against the declarations of every catalog. What programs may do with them stands in
//! `tests/resolve.rs`.
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tdc_schema::learning::Learning;
use tdc_schema::registry::Registry;
use tdc_schema::resolve::{Contracts, Fit, Proof};
use tdc_schema::schema::{Catalog, Class, ParKind, Target};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(p: &str) -> String {
    std::fs::read_to_string(root().join(p)).unwrap()
}

fn contracts() -> Contracts {
    Contracts::parse(&read("schemas/contracts.json")).unwrap()
}

/// The default target without the corrections.
fn plain() -> &'static Target {
    static T: OnceLock<Target> = OnceLock::new();
    T.get_or_init(|| {
        let r = Registry::open(&root().join("schemas")).unwrap();
        Target::new(r.catalog(None).unwrap(), r.adapters(None).unwrap()).unwrap()
    })
}

fn target() -> &'static Target {
    static T: OnceLock<Target> = OnceLock::new();
    T.get_or_init(|| plain().clone().with_contracts(&contracts()))
}

/// Every catalog of the repository with its key.
fn catalogs() -> &'static [(String, Catalog)] {
    static C: OnceLock<Vec<(String, Catalog)>> = OnceLock::new();
    C.get_or_init(|| {
        let r = Registry::open(&root().join("schemas")).unwrap();
        let load = |k: String| (k.clone(), r.catalog(Some(&k)).unwrap());
        r.keys().unwrap().into_iter().map(load).collect()
    })
}

/// Everything that a rule may name: classes, families and the abstract classes between them.
fn kinds(c: &Catalog) -> BTreeSet<&str> {
    c.classes.iter().flat_map(|(n, k)| [n.as_str(), k.family.as_str(), k.parent.as_str()]).chain(["OP"]).collect()
}

#[test]
fn every_correction_names_real_things() {
    let (c, l) = (contracts(), Learning::parse(&read("schemas/learning.json")).unwrap());
    for t in l.numbered.iter().flat_map(|r| &r.targets) {
        assert!(catalogs().iter().any(|(_, c)| c.target() == *t), "{t}");
    }
    for (key, cat) in catalogs() {
        for n in l.creation.iter().flat_map(|r| &r.classes).chain(l.plain.iter().flat_map(|r| &r.classes)) {
            assert!(cat.classes.contains_key(n), "{key}: {n}");
        }
        assert!(c.builds.contains(&cat.build), "nobody reviewed the corrections for {key}");
        let kinds = kinds(cat);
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
        for p in l.grows.iter().flat_map(|g| &g.params) {
            let (class, name) = p.split_once('.').unwrap();
            assert_eq!(cat.kind(&cat.classes[class].params[name]), ParKind::Menu, "{key}: {p}");
        }
        for p in l.numbered.iter().flat_map(|g| &g.params) {
            let (class, name) = p.split_once('.').unwrap();
            let mut hits =
                cat.classes.iter().filter(|(n, _)| class == "*" || class == *n).filter_map(|(_, k)| k.params.get(name)).peekable();
            assert!(hits.peek().is_some() && hits.all(|x| cat.kind(x) == ParKind::Menu), "{key}: {p}");
        }
        let styles: BTreeSet<_> = cat.classes.values().flat_map(|k| k.params.values()).filter_map(|p| p.style.as_deref()).collect();
        assert!(c.styles.iter().all(|s| styles.contains(s.declared.as_str())), "{key}");
    }
}

#[test]
fn contracts_of_an_older_form_are_refused_with_what_to_do() {
    let old = read("schemas/contracts.json").replacen("tdl.contracts/2", "tdl.contracts/1", 1).replacen('{', "{\"grows\": [],", 1);
    let d = Contracts::parse(&old).unwrap_err();
    assert!(d.code == "E401" && d.message.contains("tdl.contracts/1") && d.fixes[0].message.contains("learning.json"), "{d:?}");
}

#[test]
fn every_dependency_contract_names_real_references() {
    let c = contracts();
    for (key, cat) in catalogs() {
        let is_reference = |class: &str, p: &String| cat.classes[class].params.get(p).is_some_and(|x| cat.reference(x).is_some());
        for d in &c.delays {
            assert!(d.wires || !d.params.is_empty(), "{key}: {d:?}");
            assert!(d.classes.iter().all(|k| d.params.iter().all(|p| is_reference(k, p))), "{key}: {d:?}");
        }
        for r in &c.reads {
            for p in &r.params {
                let (class, name) = p.split_once('.').unwrap();
                assert!(is_reference(class, &name.to_string()) && r.up_to.iter().all(|u| is_reference(class, u)), "{key}: {p}");
                // One reference is late or partial, never both.
                assert!(!c.delays.iter().any(|d| d.classes.iter().any(|k| k == class) && d.params.iter().any(|q| q == name)), "{p}");
                let takes = &cat.reference(&cat.classes[class].params[name]).unwrap();
                let named: Vec<&Class> = cat.classes.iter().filter(|(n, _)| cat.is_a(n, takes)).map(|x| x.1).collect();
                // What a row leaves out exists on the operators that it speaks of.
                assert!(r.without.iter().all(|w| named.iter().any(|k| k.params.contains_key(w))), "{key}: {r:?}");
            }
        }
        for r in c.references.iter().filter(|r| !r.called.is_empty()) {
            let (class, _) = r.params[0].split_once('.').unwrap();
            assert!(r.called.iter().all(|n| !cat.classes[class].params.contains_key(n)), "{key}: {r:?} is a parameter itself");
        }
    }
}

#[test]
fn every_class_of_component_is_reviewed() {
    let c = contracts();
    for (key, cat) in catalogs() {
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
    for (key, cat) in catalogs() {
        let kinds = kinds(cat);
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
    let t = plain().clone().with_contracts(&other);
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
fn the_report_accounts_for_every_discrepancy() {
    let t = target();
    let v = t.conflicts(false);
    let n = |k: &str| v["resolutions"][k].as_u64().unwrap();
    assert_eq!(v["discrepancies"].as_u64().unwrap(), n("normalized") + n("confirmed") + n("inferred") + n("incomplete") + n("unresolved"));
    for how in ["unresolved", "incomplete"] {
        let listed: usize = v[how].as_array().unwrap().iter().map(|g| g["parameters"].as_array().unwrap().len()).sum();
        assert_eq!(listed as u64, n(how));
    }
    let all = t.conflicts(true);
    let rows = all["parameters"].as_array().unwrap();
    assert_eq!(rows.len() as u64, v["discrepancies"].as_u64().unwrap() + n("corrected") + n("added"));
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
    let open = ["unresolved", "incomplete"].iter().map(|k| bare["resolutions"][k].as_u64().unwrap()).sum::<u64>();
    assert_eq!(open + read, bare["discrepancies"].as_u64().unwrap());
    assert_eq!(bare["resolutions"]["normalized"], json!(read));
}

#[test]
fn corrections_belong_to_builds_and_leave_the_fingerprint_alone() {
    assert_eq!(plain().fingerprint(), target().fingerprint());
    let mut other = contracts();
    other.builds = vec!["2024.1".into()];
    let t = plain().clone().with_contracts(&other);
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
        let mut v: Value = serde_json::from_str(&read("schemas/contracts.json")).unwrap();
        edit(&mut v);
        assert_eq!(Contracts::parse(&v.to_string()).unwrap_err().code, "E401", "{what}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]
    /// The declaration decides unless a correction exists, and a correction never leaves a source without a clear answer.
    #[test]
    fn fits_follow_the_declaration_or_a_correction(a in any::<prop::sample::Index>(), b in any::<prop::sample::Index>()) {
        let (t, all) = (target(), references());
        let names = &t.catalog.classes;
        let ((class, param), source) = (all[a.index(all.len())], names.keys().nth(b.index(names.len())).unwrap());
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
        prop_assert_eq!(plain().fit(class, param, source), if declared { Fit::Yes } else { Fit::No });
    }
}

/// Class and name of every parameter of the default catalog that is a reference.
fn references() -> &'static [(&'static str, &'static str)] {
    static R: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    R.get_or_init(|| {
        let c = &target().catalog;
        let of = |(n, k): (&'static String, &'static Class)| {
            k.params.iter().filter(|(_, x)| c.reference(x).is_some()).map(move |(p, _)| (n.as_str(), p.as_str()))
        };
        c.classes.iter().flat_map(of).collect()
    })
}

#[test]
fn rules_about_wires_and_contents_name_real_things() {
    let c = contracts();
    for (key, cat) in catalogs() {
        let kinds = kinds(cat);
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
