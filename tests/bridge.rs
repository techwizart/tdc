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

fn fixture(name: &str) -> Value {
    serde_json::from_str(&common::read(&format!("tests/fixtures/bridge/{name}.json"))).unwrap()
}

fn rows<'a>(v: &'a Value, name: &str) -> impl Iterator<Item = [&'a str; 3]> {
    let all = v[name].as_array().unwrap();
    assert!(all.len() > 5, "{name}");
    all.iter().map(|r| [0, 1, 2].map(|i| r[i].as_str().unwrap()))
}

/// Dots alone start at the operator itself, names in the network around it: in parameters, in code, and in a TDXN document.
#[test]
fn the_table_of_paths_agrees_with_the_python_host() {
    use tdl::graph::{call, inward, outward, relative, resolve};
    let v = fixture("paths");
    for [at, name, text] in rows(&v, "relative") {
        assert_eq!((relative(at, name).as_str(), resolve(at, text).as_str()), (text, name), "{at}");
    }
    // Code of an operator inside a component that got another name goes on meaning the same one.
    let new = |x: &str| (x == "leg/knee").then(|| "leg/joint".to_string());
    assert_eq!(tdl::graph::readdress("op('..').par.W", "leg/knee/m", "leg/joint/m", &new), "op('../joint').par.W");
    rows(&v, "resolve").for_each(|[at, text, name]| assert_eq!(resolve(at, text), name, "{at} {text}"));
    rows(&v, "call").for_each(|[at, name, text]| assert_eq!(call(at, name), text, "{at} {name}"));
    rows(&v, "inward").for_each(|[at, text, names]| assert_eq!(inward("/project1/x", at, text), names, "{at} {text}"));
    rows(&v, "outward").for_each(|[at, names, text]| assert_eq!(outward("/project1/x", at, names), text, "{at} {names}"));
}

/// The bridge takes every list of controls that the compiler lets through, and calls the parameters of every block the same.
#[test]
fn the_table_of_controls_agrees_with_the_python_host() {
    use serde_json::json;
    use tdl::controls::{self as c, definitions, find, problem};
    let v = fixture("controls");
    assert_eq!(
        v["limits"],
        json!({"text": c::TEXT, "name": c::NAME, "controls": c::CONTROLS, "rows": c::ROWS, "most": tdl::readiness::MOST})
    );
    let one = |name: String| json!({"kind": "toggle", "label": "x", "default": true, "name": name});
    let letters = |i: usize| i.to_string().bytes().map(|b| (b - b'0' + b'a') as char).collect::<String>();
    let many = |n: usize, first: &str| (0..n).map(|i| one(format!("{first}{}", letters(i)))).collect::<Vec<_>>();
    let text = |n: usize| {
        let mut o = one("A".into());
        o["help"] = json!("ä".repeat(n));
        vec![o]
    };
    let name = |n: usize| vec![one(format!("A{}", "a".repeat(n - 1)))];
    let block = |n: usize| vec![json!({"name": "Q", "label": "Q", "kind": "sequence", "default": 1, "rows": many(n, "a")})];
    let at = |more: usize| [text(c::TEXT + more), name(c::NAME + more), many(c::CONTROLS + more, "A"), block(c::ROWS + more)];
    let lists = |k: &str| v[k].as_array().unwrap().iter().map(|l| l.as_array().unwrap().clone()).collect::<Vec<_>>();
    lists("good").into_iter().chain(at(0)).for_each(|l| assert_eq!(problem(&l), None));
    lists("bad").into_iter().chain(at(1)).for_each(|l| assert!(problem(&l).is_some(), "{l:?}"));
    let own = definitions(&v["list"].to_string());
    let ty = |kind: &Value| {
        kind.as_str().map(|k| match k {
            "sequence" => "ParSequence",
            "xy" => "ParXYZW",
            _ => "ParFloat",
        })
    };
    for r in v["names"].as_array().unwrap() {
        assert_eq!(find(&own, r[0].as_str().unwrap()).map(|p| p.ty.as_str()), ty(&r[1]), "{r}");
    }
}

#[test]
fn the_table_of_values_agrees_with_the_python_host() {
    use tdl::schema::ParKind;
    for r in fixture("values").as_array().unwrap() {
        let kind = match r[0].as_str().unwrap() {
            "float" => ParKind::Float,
            "int" => ParKind::Int,
            "bool" => ParKind::Bool,
            "string" => ParKind::Str,
            "menu" => ParKind::Menu,
            _ => ParKind::Ref(vec!["OP".into()]),
        };
        // `tdxn`: a document may write a switch as a number, a plan never does.
        assert_eq!(kind.stores(&r[1]), Some(r[2] == true || r[2] == "tdxn"), "{r}");
    }
}
