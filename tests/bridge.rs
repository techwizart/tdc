//! The canonical form is written twice, here and in `bridge/canon.py`. Both must agree on the same vectors.

use crate::common;
use serde_json::Value;
use tdl::canon;
use tdl::kernel::own::{Facts, Fate, Origin, fate};

#[test]
fn canonical_form_agrees_with_the_python_host() {
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/canonical.json")).unwrap();
    assert!(rows.len() > 20);
    for r in rows {
        let text = r["text"].as_str().unwrap();
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(canon::canonical(&v), r["canonical"].as_str().unwrap(), "{text}");
        assert_eq!(canon::digest(&v), r["sha256"].as_str().unwrap(), "{text}");
    }
}

/// What may happen to a custom parameter is decided twice as well: here for the proof, in `bridge/rules.py` for the write.
#[test]
fn the_table_of_ownership_agrees_with_the_python_host() {
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/ownership.json")).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for r in &rows {
        let is = |k: &str| r[0][k].as_bool().unwrap();
        let origin = match r[0]["origin"].as_str().unwrap() {
            "program" => Origin::Program,
            "adopted" => Origin::Adopted,
            "person" => Origin::Person,
            o => panic!("unknown origin {o}"),
        };
        let used = !r[0]["used"].as_array().unwrap().is_empty();
        let f = Facts {
            exists: is("exists"),
            origin,
            wanted: is("wanted"),
            fits: is("fits"),
            survives: is("survives"),
            moved: is("moved"),
            used,
            exported: is("exported"),
        };
        let (what, asks) = fate(f);
        assert_eq!((format!("{what:?}").to_lowercase().as_str(), asks), (r[1].as_str().unwrap(), r[2].as_bool().unwrap()), "{f:?}");
        seen.insert(format!("{f:?}"));
    }
    assert_eq!(seen.len(), 3 * 128, "the table must hold every case");
}

fn every_case() -> Vec<Facts> {
    let mut v = vec![];
    for origin in [Origin::Program, Origin::Adopted, Origin::Person] {
        for b in 0u8..128 {
            let x = |i: u8| b >> i & 1 == 1;
            v.push(Facts { exists: x(0), origin, wanted: x(1), fits: x(2), survives: x(3), moved: x(4), used: x(5), exported: x(6) });
        }
    }
    v
}

/// The whole domain, so these are proofs and not samples.
#[test]
fn nothing_of_a_person_is_lost_without_a_yes() {
    for f in every_case() {
        let (fate, asks) = fate(f);
        let destroys = matches!(fate, Fate::Remove | Fate::Remake);
        assert!(!f.exported || !f.wanted || !matches!(fate, Fate::Remake | Fate::Reset), "an export is lost: {f:?}");
        assert!(f.origin == Origin::Program || !destroys, "{f:?}");
        if destroys || fate == Fate::Reset {
            assert!(asks || !(f.moved && !(f.survives && fate == Fate::Remake)), "a value is lost silently: {f:?}");
            assert!(asks || !f.used || fate == Fate::Reset, "a reader loses its source silently: {f:?}");
        }
        assert_eq!(fate == Fate::Adopt, f.exists && f.wanted && f.fits && f.origin == Origin::Person);
        assert!(fate != Fate::Adopt || asks);
        assert!(f.exists || matches!(fate, Fate::Nothing | Fate::Make));
        // What is wanted ends up there, or the change is refused.
        assert_eq!(f.wanted, !matches!(fate, Fate::Nothing | Fate::Remove | Fate::Release), "{f:?}");
    }
}

/// What happens to operators that TouchDesigner put into a new component. The whole domain, here and in the bridge.
#[test]
fn the_table_of_gifts_agrees_with_the_python_host() {
    use tdl::kernel::own::{Gift, Given, gift};
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/gifts.json")).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for r in &rows {
        let is = |k: &str| r[0][k].as_bool().unwrap();
        let g = Given { fresh: is("fresh"), untouched: is("untouched"), used: is("used"), asked: is("asked"), leaves: is("leaves") };
        let (what, asks) = gift(g);
        assert_eq!((format!("{what:?}").to_lowercase().as_str(), asks), (r[1].as_str().unwrap(), r[2].as_bool().unwrap()), "{g:?}");
        // Work of a person never goes, and what exists already goes only with a yes.
        assert!(what != Gift::Goes || g.fresh || g.untouched && !g.used && asks);
        assert_eq!(what == Gift::Stays, !g.asked && !g.leaves);
        seen.insert(format!("{g:?}"));
    }
    assert_eq!(seen.len(), 32);
}

/// What a bind names, however it is written. Both sides compare binds in this form.
#[test]
fn the_table_of_binds_agrees_with_the_python_host() {
    use tdl::graph::{EXTERNAL, ROOT_NAME, valid_path};
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/binds.json")).unwrap();
    assert!(rows.len() > 30);
    let known = |n: &str| Some(tdl::snapshot::local(n, common::ROOT)).filter(|l| *l == ROOT_NAME || valid_path(l)).map(String::from);
    for r in &rows {
        let raw = serde_json::json!({"mode": "bind", "expr": r[1]});
        let v = tdl::snapshot::bind(r[0].as_str().unwrap(), &raw, &known);
        let name = v["target"].as_str().map(|t| t.strip_prefix(EXTERNAL).unwrap_or(t));
        let got = name.map_or(Value::Null, |n| serde_json::json!([n, v["param"]]));
        assert_eq!(got, r[2], "{r}");
        assert!(v["mode"] == "bind" || v["raw"] == raw, "{r}");
    }
}

/// Whether a parameter of a component goes over to another version of its file. Asked by the program and again by the bridge.
#[test]
fn the_table_of_new_versions_agrees_with_the_python_host() {
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/carries.json")).unwrap();
    assert!(rows.len() > 20);
    for r in &rows {
        let to = r[1].as_object().map(|_| {
            let mut v = r[1].clone();
            (v["label"], v["page"]) = ("x".into(), "y".into());
            serde_json::from_value::<tdl::custom::Told>(v).unwrap()
        });
        assert_eq!(tdl::plan::carries(&r[0], to.as_ref()), r[2].as_str().unwrap(), "{r}");
    }
}
