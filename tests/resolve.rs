//! What programs may do with reference parameters. The reviewed corrections themselves, against every catalog, stand in
//! `crates/tdc-schema/tests/corrections.rs`.
use crate::common::*;
use serde_json::json;
use tdl::diag::{Diagnostic, Res};
use tdl::resolve::Fit;
use tdl::schema::Target;
use tdl::snapshot::{Object, Snapshot};

fn plain() -> Target {
    let (c, a) = target().clone().into_parts();
    ok(Target::new(c, a))
}

/// Two operators, the second of which refers to the first.
fn refers(source: &str, class: &str, param: &str) -> Res<Vec<Diagnostic>> {
    let text = format!(
        "(module t)\n(defpatch main []\n  (let [a (td/{source} :id \"a\")\n        b (td/{class} :id \"b\" :{param} (ref a))]\n    (outputs :b b)))"
    );
    compile_with(&text, &Default::default(), "main").map(|r| r.1)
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
