//! What a running TouchDesigner told about built-in operators, and what becomes of it. The answers here are made up from the catalogs themselves;
//! `tests/bridge/test_learn.py` asks a stand-in for them.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tdl::custom::Learned;
use tdl::learned::{Answers, SAYS};
use tdl::registry::Registry;
use tdl::resolve::{Contents, Creation, Proof};
use tdl::schema::{Catalog, Class, Evidence, LABEL, ParKind, Param, Params, Target};

fn registry() -> Registry {
    Registry::open(&root().join("schemas")).unwrap()
}

/// Every target of the repository with the list of inputs, before a TouchDesigner told anything.
fn targets() -> &'static [Target] {
    static T: OnceLock<Vec<Target>> = OnceLock::new();
    T.get_or_init(|| {
        let r = registry();
        let load = |key: String| {
            let ports = tdl::schema::Ports::parse(&read("schemas/ports.json")).unwrap();
            let bare = Catalog::load_declared(&r.file(Some(&key))).unwrap();
            r.target(Some(&key), None).unwrap().with_ports(ports).with_catalog(bare)
        };
        r.keys().unwrap().into_iter().map(load).collect()
    })
}

/// One of them, or that of the default catalog.
fn declared(key: Option<&str>) -> &'static Target {
    let r = registry();
    let key = key.unwrap_or(r.default_key());
    targets().iter().find(|t| t.catalog.key() == key).unwrap()
}

/// The numbers of inputs that `ports.json` has from the very build of a target.
fn counted(t: &Target, name: &str) -> Option<[u32; 2]> {
    let p = tdl::schema::Ports::parse(&read("schemas/ports.json")).unwrap();
    let same = p.build == t.catalog.build && p.platform.as_ref() == Some(&t.catalog.platform);
    p.classes.get(name).copied().filter(|_| same)
}

/// A TouchDesigner that agrees with every declaration, as it answers for one class.
fn agrees(t: &Target, name: &str) -> Learned {
    let k = &t.catalog.classes[name];
    let one = |(n, p): (&String, &Param)| {
        let mut v = json!({"type": p.ty, "label": format!("The {n}"), "page": p.page, "style": p.style.clone().unwrap_or_default()});
        if let Some(m) = &p.menu {
            v["menu"] = json!(m.values);
        }
        if let Some(d) = &p.default {
            v["default"] = d.value.clone();
        }
        if let Some(r) = &p.range {
            v["range"] = r.value.clone();
        }
        (n.clone(), v)
    };
    let params: BTreeMap<String, Value> = k.params.iter().filter(|p| p.1.ty != "ParHeader").map(one).collect();
    let own = t.adapters.classes.get(name);
    let [least, most] = counted(t, name).unwrap_or([own.map_or(0, |a| a.min_inputs.into()), 9999]);
    let outputs = own.map_or(1, |a| a.outputs);
    let text = t.text(name).map(|x| if x.table { "table" } else { "text" });
    let hangs = t.stands_under(name, None) == tdl::resolve::Fit::Yes;
    serde_json::from_value(
        json!({"label": name, "family": k.family, "custom": false, "min_inputs": least, "max_inputs": most, "outputs": outputs,
        "params": params, "groups": k.groups, "text": text, "hangs": hangs}),
    )
    .unwrap()
}

fn with(t: &Target, told: impl IntoIterator<Item = (String, Learned)>) -> Target {
    let mut a = Answers::new(&t.catalog, false);
    told.into_iter().for_each(|(n, k)| a.note(&t.catalog, &n, k, true));
    let mut c = t.catalog.clone();
    ok(a.extend(&mut c));
    ok(Catalog::parse(c.to_json().as_bytes()));
    t.clone().with_catalog(c)
}

/// One class of the default target with a changed answer.
fn asked(name: &str, change: impl Fn(&mut Value)) -> (Target, Class) {
    let t = declared(None);
    let mut v = json!(agrees(t, name));
    change(&mut v);
    let t = with(t, [(name.to_string(), serde_json::from_value(v).unwrap())]);
    let k = t.catalog.classes[name].clone();
    (t, k)
}

fn says(k: &Class, p: &str) -> Vec<String> {
    k.params.get(p).unwrap().conflicts.iter().filter(|c| c.starts_with(SAYS)).cloned().collect()
}

fn diagnostics(t: &Target, body: &str) -> Vec<String> {
    let (libs, text) = (BTreeMap::new(), format!("(module t)\n(defpatch main []\n {body})"));
    let job = tdl::compiler::Job {
        file: "t.tdl",
        text: &text,
        sources: &libs,
        patch: "main",
        target: t,
        budget: Default::default(),
        strict: false,
    };
    match job.logical() {
        Ok(l) => l.warnings.iter().map(|d| format!("{} {}", d.code, d.message)).collect(),
        Err(d) => vec![format!("{} {}", d.code, d.message)],
    }
}

#[test]
fn a_touchdesigner_that_agrees_gives_no_conflict_and_closes_what_the_help_lists() {
    for t in targets() {
        let all: Vec<(String, Learned)> = t.catalog.classes.keys().map(|n| (n.clone(), agrees(t, n))).collect();
        let after = with(t, all);
        // Only where the adapter and the counted inputs do not agree with each other, nobody can agree with both.
        let split = |n: &str| {
            let a = &t.adapters.classes[n];
            counted(t, n).is_some_and(|c| u32::from(a.min_inputs) < c[0] || a.max_inputs.is_none_or(|m| u32::from(m) > c[1]))
        };
        let left: Vec<Value> = after.contradictions().into_iter().filter(|r| !split(r["class"].as_str().unwrap())).collect();
        assert_eq!(left, Vec::<Value>::new(), "{}", t.catalog.target());
        assert!(after.learnable().is_empty());
        assert_ne!(after.fingerprint(), t.fingerprint());
        for (n, k) in &t.catalog.classes {
            let new = &after.catalog.classes[n];
            assert_eq!(new.params.keys().collect::<Vec<_>>(), k.params.keys().collect::<Vec<_>>());
            assert_eq!(new.groups, k.groups, "{n}");
            assert_eq!(new.observed.as_ref().unwrap().inputs.is_some(), k.family != "COMP");
            for (p, x) in &k.params {
                let y = &new.params[p];
                assert_eq!(says(new, p), Vec::<String>::new(), "{n}.{p}");
                assert_eq!((&y.ty, y.default.as_ref().map(|d| &d.value)), (&x.ty, x.default.as_ref().map(|d| &d.value)), "{n}.{p}");
                let documented = x.menu.as_ref().is_some_and(|m| !m.is_borrowed());
                let menu = t.catalog.kind(x) == ParKind::Menu;
                // Two sources that know nothing of each other name the same items. A list of other classes is no such source, and a text has none.
                assert_eq!(y.menu.as_ref().is_some_and(|m| m.closed), documented && menu, "{n}.{p}");
                if let (Some(a), Some(b)) = (&x.menu, &y.menu) {
                    assert_eq!(a.values, b.values, "{n}.{p}");
                }
            }
        }
        let (a, b) = (t.audit(false), after.audit(false));
        let n = |v: &Value, f: &str, s: &str| v["features"][f][s].as_u64().unwrap();
        for f in ["parameters: menu", "parameters: type", "inputs: number", "outputs: number"] {
            let known = if f == "inputs: number" { after.contradictions().len() as u64 } else { 0 };
            assert_eq!(n(&b, f, "conflicting"), known, "{f}");
            assert!(n(&b, f, "supported") >= n(&a, f, "supported"), "{f}");
        }
    }
}

#[test]
fn only_harmless_operators_are_made_unasked() {
    for t in targets() {
        let (all, code) = (t.creations(), &t.adapters.code);
        assert_eq!(all.len(), t.catalog.classes.len());
        for (n, how) in &all {
            let k = &t.catalog.classes[*n];
            let risky = matches!(how, Creation::Risky(_));
            // An external file is a parameter of every component and says nothing about one of them.
            let shared = |p: &str| t.catalog.classes.values().filter(|x| x.family == k.family).all(|x| x.params.contains_key(p));
            let file = k.params.iter().any(|(p, x)| ["ParFile", "ParFileSave", "ParFolder"].contains(&x.ty.as_str()) && !shared(p));
            let filled = t.contents(n).is_some_and(|c| c.contents == Contents::Own);
            if code.runs_code(n) || file || filled {
                assert!(risky, "{n}");
            }
            for p in ["netaddress", "address", "port", "url", "device", "active"].iter().filter(|p| k.params.contains_key(p) && !shared(p))
            {
                assert!(risky || matches!(t.kind(n, p), ParKind::Ref(_)), "{n}.{p}");
            }
            if *how == Creation::Harmless {
                let reviewed = t.contents(n).is_some_and(|c| c.contents == Contents::Program && c.evidence == Proof::Confirmed);
                assert!(t.takes(n).is_some() || reviewed, "{n}: nobody ever made one");
            }
        }
        let count = |f: &dyn Fn(&Creation) -> bool| all.values().filter(|c| f(c)).count();
        assert!(count(&|c| *c == Creation::Harmless) > all.len() / 3);
        // An operator of the future: its parameters speak against it, or nobody knows it.
        let mut c = t.catalog.clone();
        let row = |params: Value| {
            serde_json::from_value::<Class>(json!({"family": "CHOP", "parent": "CHOP", "file": "x", "params": params})).unwrap()
        };
        c.classes.insert("futureCHOP".into(), row(json!({"amount": {"type": "ParFloat", "page": "Future"}})));
        c.classes.insert("remoteCHOP".into(), row(json!({"localaddress": {"type": "ParStrMenu", "page": "Future"}})));
        let t = t.clone().with_catalog(c);
        assert!(matches!(t.creations()["futureCHOP"], Creation::Unknown(_)));
        let Creation::Risky(why) = &t.creations()["remoteCHOP"] else { panic!("a network address") };
        assert!(why[0].contains("network") && why[0].contains("localaddress"), "{why:?}");
    }
    // Some say nothing about themselves in their declarations, others only in the name of a reference.
    for t in targets() {
        let all = t.creations();
        for n in [
            "nuitrackCHOP",
            "nuitrackTOP",
            "midiinmapCHOP",
            "oculusriftSOP",
            "zedSOP",
            "facetrackSOP",
            "mosysTOP",
            "stypeTOP",
            "audiondiCHOP",
            "examineDAT",
        ] {
            assert!(matches!(all[n], Creation::Risky(_)), "{n}: {:?}", all[n]);
        }
        // A new class of that kind is not known to be harmless, even if somebody once counted its inputs.
        assert!(matches!(all["modelSOP"], Creation::Unknown(_)));
        assert_eq!(all["nullTOP"], Creation::Harmless);
        // The help names what the declarations leave out.
        let words = ["sensor", "tracking", "SDK", "headset", "microphone", "webcam", "kinect", "socket", "protocol", "MIDI", " IP "];
        for (n, _) in all.iter().filter(|c| *c.1 == Creation::Harmless) {
            let about = t.texts().class(n).about;
            assert!(!words.iter().any(|w| about.contains(w)), "{n}: {about}");
        }
    }
    // Without the reviewed rules nobody knows anything.
    let bare = Target::new(registry().catalog(None).unwrap(), registry().adapters(None).unwrap()).unwrap();
    assert!(bare.creations().values().all(|c| matches!(c, Creation::Unknown(_))));
}

#[test]
fn gaps_are_filled_and_declarations_stay() {
    // A type that nobody declared, a parameter that nobody listed, and one that this TouchDesigner lacks.
    let t = declared(None);
    let gap = |k: &Class| k.params.iter().find(|(_, p)| t.catalog.kind(p) == ParKind::Unknown).map(|p| p.0.clone());
    let (class, name) = t.catalog.classes.iter().find_map(|(n, k)| Some((n.clone(), gap(k)?))).unwrap();
    let (_, k) = asked(&class, |v| {
        v["params"][&name]["type"] = json!("ParFloat");
        v["params"][&name]["default"] = json!(0.5);
        v["params"]["brandnew"] = json!({"type": "ParInt", "label": "Brand New", "page": "New", "style": "Int", "range": [0, null]});
        v["params"]["secret"] = json!({"type": "ParInt", "label": "Old", "page": "New", "style": "Int", "hidden": true});
    });
    assert_eq!((k.params[&name].ty.as_str(), k.params[&name].default.as_ref().unwrap().evidence), ("ParFloat", Evidence::Observed));
    assert_eq!(k.params["brandnew"].range.as_ref().unwrap().value, json!([0, null]));
    assert_eq!(says(&k, "brandnew").len(), 1);
    assert!(!k.params.contains_key("secret"));

    let (t, k) = asked("mathCHOP", |v| {
        v["params"].as_object_mut().unwrap().remove("gain");
        v["params"]["postoff"] = json!({"type": "ParStr", "label": "x", "page": "x", "style": "Str", "default": "a"});
        v["params"]["integer"]["read_only"] = json!(true);
        v["groups"] = json!({"range": ["preoff", "postoff"], "fromrange1": ["fromrange1", "postoff"]});
    });
    assert!(says(&k, "gain")[0].contains("no such parameter"));
    assert_eq!((k.params["postoff"].ty.as_str(), &k.params["postoff"].default), ("ParFloat", &None));
    assert!(says(&k, "postoff")[0].contains("says ParStr, declared is ParFloat"));
    assert_eq!(k.groups["range"], ["preoff", "postoff"]);
    assert_eq!(k.params["preoff"].group.as_deref(), Some("range"));
    let two = t.findings_of("mathCHOP", "gain", &k.params["gain"]);
    assert_eq!(two.iter().map(|f| f.resolution).collect::<Vec<_>>(), ["unresolved"]);
    let said = diagnostics(
        &t,
        "(let [k (td/constantCHOP :id \"k\") m (td/mathCHOP :id \"m\" :inputs [k] :gain 2.0 :integer \"round\")] (outputs :m m))",
    );
    assert!(said.iter().any(|d| d.starts_with("W326") && d.contains("integer")), "{said:?}");
}

#[test]
fn a_numbered_list_is_no_news_and_its_limit_is_a_fact() {
    let (_, k) = asked("constantCHOP", |v| {
        let first = v["params"]["const0value"].clone();
        for p in ["const0value", "const1value"] {
            v["params"][p] = first.clone();
            v["params"][p]["sequence"] = json!("const");
        }
        v["params"]["const"]["range"] = json!([null, 40]);
        v["params"].as_object_mut().unwrap().remove("const0name");
    });
    assert!(!BTreeMap::contains_key(&k.params, "const1value"));
    // A new operator may have a list without a single block.
    assert!(says(&k, "const0name").is_empty() && says(&k, "const0value").is_empty());
    assert_eq!(k.params["const"].range.as_ref().unwrap().value, json!([null, 40]));
    assert_eq!(k.params["const"].ty, Params::SEQUENCE);
}

#[test]
fn numbers_of_connectors_find_mistakes_offline() {
    let body = |more: &str| format!("(let [a (td/rampTOP :id \"a\") b (td/nullTOP :id \"b\" :inputs [{more}])] (outputs :b b))");
    let bare = declared(None);
    assert!(!diagnostics(bare, &body("(port a 1)")).iter().any(|d| d.starts_with("E320")));
    let (t, _) = asked("rampTOP", |v| (v["outputs"], v["max_inputs"]) = (json!(1), json!(0)));
    assert!(diagnostics(&t, &body("(port a 1)"))[0].starts_with("E320"));
    assert_eq!(t.takes("rampTOP").map(|k| (k.most, k.elsewhere)), Some((0, None)));
    // A component has the connectors that its contents give it, so a new one says nothing about the class.
    let (t, k) = asked("baseCOMP", |v| (v["outputs"], v["max_inputs"]) = (json!(0), json!(0)));
    assert_eq!((k.observed.unwrap().inputs, t.outputs("baseCOMP"), t.takes("baseCOMP")), (None, None, None));
}

#[test]
fn labels_decide_nothing_and_the_file_is_always_the_same() {
    let t = declared(None);
    let told = |label: &str| {
        let mut k = agrees(t, "mathCHOP");
        k.params.values_mut().for_each(|p| p.label = label.into());
        k
    };
    let (a, b) = (with(t, [("mathCHOP".into(), told("one"))]), with(t, [("mathCHOP".into(), told("two"))]));
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_eq!((a.told("mathCHOP", "gain").label, b.told("mathCHOP", "gain").label), ("one", "two"));
    let file = |order: &[&str]| {
        let mut x = Answers::new(&t.catalog, false);
        order.iter().for_each(|n| x.note(&t.catalog, n, agrees(t, n), true));
        x.to_json()
    };
    assert_eq!(file(&["mathCHOP", "nullCHOP"]), file(&["nullCHOP", "mathCHOP"]));

    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("td-x.json");
    std::fs::write(&catalog, t.catalog.to_json()).unwrap();
    std::fs::write(Answers::place(&catalog), file(&["mathCHOP", "nullCHOP"])).unwrap();
    let got = ok(Catalog::load(&catalog));
    let seen: BTreeSet<&str> = got.classes.iter().filter(|k| k.1.observed.is_some()).map(|k| k.0.as_str()).collect();
    assert_eq!(seen, BTreeSet::from(["mathCHOP", "nullCHOP"]));
    assert_eq!(ok(Catalog::load_declared(&catalog)), t.catalog);
    // Answers about another build, and a file that is none.
    let other = file(&["mathCHOP"]).replace(&t.catalog.build, "2099.1");
    for text in [other.as_str(), "{}", "nonsense"] {
        std::fs::write(Answers::place(&catalog), text).unwrap();
        assert_eq!(code(Catalog::load(&catalog)), "E401", "{text:.20}");
    }
}

#[test]
fn a_new_project_takes_the_answers_along() {
    let d = tempfile::tempdir().unwrap();
    let schemas = d.path().join("schemas");
    copy_dir(&root().join("schemas"), &schemas);
    let t = declared(None);
    let mut a = Answers::new(&t.catalog, false);
    a.note(&t.catalog, "mathCHOP", agrees(t, "mathCHOP"), true);
    std::fs::write(Answers::place(&Registry::open(&schemas).unwrap().file(None)), a.to_json()).unwrap();
    // The answers beside a catalog are no catalog.
    assert_eq!(Registry::open(&schemas).unwrap().keys().unwrap(), registry().keys().unwrap());
    let s = schemas.to_str().unwrap();
    let key = t.catalog.key();
    let (code, out) = run_tdl(d.path(), &["new", "fresh", "http://127.0.0.1:9876/mcp", "--schemas", s, "--catalog", &key]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = run_tdl(&d.path().join("fresh"), &["schema", "inspect", "mathCHOP", "chopop", "--schemas", s]);
    assert_eq!(code, 0, "{out}");
    let menu = &serde_json::from_str::<Value>(&out).unwrap()["declared"]["menu"];
    assert_eq!((&menu["closed"], &menu["source"]), (&json!(true), &json!(format!("TouchDesigner {}", t.catalog.target()))));
}

#[test]
fn a_default_of_another_kind_is_no_answer() {
    let (_, k) = asked("mathCHOP", |v| {
        v["params"]["chopop"]["default"] = json!(2);
        v["params"]["interppars"]["default"] = json!(1);
        v["params"]["gain"]["default"] = json!(1);
    });
    let default = |p: &str| k.params[p].default.as_ref().map(|d| d.value.clone());
    assert_eq!((default("chopop"), default("interppars"), default("gain")), (None, Some(json!(true)), Some(json!(1))));
}

#[test]
fn the_state_of_the_parameter_window_is_no_news() {
    let t = &targets()[0];
    let name = t.catalog.classes.keys().find(|n| n.ends_with("CHOP")).unwrap().clone();
    let mut told = agrees(t, &name);
    let view = json!({"type": "ParPython", "label": "Page Index", "page": "", "style": "Int", "varies": ["default"]});
    told.params.insert("pageindex".into(), serde_json::from_value(view).unwrap());
    let own = json!({"type": "ParFloat", "label": "Angle", "page": "", "style": "Float"});
    told.params.insert("notdeclared".into(), serde_json::from_value(own).unwrap());
    let c = &with(t, [(name.clone(), told)]).catalog.classes[&name];
    assert!(!c.params.contains_key("pageindex"));
    assert!(c.params["notdeclared"].conflicts.iter().any(|x| x.starts_with(SAYS)));
}

/// Texts of an answer that a person or a computer could stand behind, with the place where they stand.
fn texts(class: &str, k: &Learned) -> Vec<(String, String)> {
    let mut all = vec![(class.to_string(), k.label.clone())];
    all.extend(k.groups.keys().map(|g| (class.to_string(), g.clone())));
    for (n, p) in &k.params {
        let menus = p.menu.iter().chain(&p.menu_labels).flatten().cloned();
        let one = [n.clone(), p.label.clone(), p.page.clone(), p.style.clone(), p.default.as_str().unwrap_or_default().into()];
        all.extend(one.into_iter().chain(menus).map(|t| (format!("{class}.{n}"), t)));
    }
    all
}

/// What names a place on one computer or in one network, or a person: a path, a drive, an address, a computer as Windows names it.
fn private(text: &str) -> bool {
    let numbers = |w: &str| w.split('.').filter(|n| n.parse::<u8>().is_ok()).count() == 4 && w.split('.').count() == 4;
    let word = |w: &str| {
        let drive = w.as_bytes().get(1) == Some(&b':') && w.as_bytes()[0].is_ascii_alphabetic() && w.len() > 2;
        let path = w.len() > 1 && w.starts_with(['/', '~']);
        drive || path || numbers(w) || w.contains("DESKTOP-") || w.contains("LAPTOP-") || w.contains("//")
    };
    text.contains(['\\', '@']) || text.split_whitespace().any(word)
}

#[test]
fn shipped_answers_hold_facts_about_operators_and_nothing_about_a_computer() {
    for bad in ["C:/x", "C:\\x", "/home/x", "see ~/x", "10.0.0.7", "DESKTOP-1AB2", "x@y.org", "http://x"] {
        assert!(private(bad), "{bad}");
    }
    let r = registry();
    let mut files = 0;
    for key in r.keys().unwrap() {
        let file = r.file(Some(&key));
        let Some(a) = ok(Answers::beside(&file)) else { continue };
        files += 1;
        let t = declared(Some(&key));
        assert!(!a.modeled && a.failed.is_empty() && a.silent.is_empty() && a.classes.len() > 100, "{key}");
        // Judged again from the declarations of this catalog, it is the same file to the byte.
        let mut again = Answers::new(&t.catalog, false);
        let rules = t.creations();
        for (n, k) in &a.classes {
            again.note(&t.catalog, n, k.clone(), rules[n.as_str()] == Creation::Harmless);
        }
        assert!(again.to_json() == std::fs::read_to_string(Answers::place(&file)).unwrap(), "{key}: the rules would write another file");
        for (n, k) in &a.classes {
            for (at, text) in texts(n, k) {
                assert!(!private(&text), "{key}: {at} says {text:?}");
            }
            for (p, x) in &k.params {
                let names = x.ty.starts_with("ParFile") || x.ty == "ParFolder";
                assert!(!names || x.default.as_str().is_none_or(str::is_empty), "{key}: {n}.{p} names a file");
            }
        }
        // What the catalog says about itself, and that every learned fact names the TouchDesigner that told it.
        let c = r.catalog(Some(&key)).unwrap();
        let source = format!("TouchDesigner {}", c.target());
        assert!(a.classes.keys().all(|n| c.classes[n].observed.as_ref().is_some_and(|o| o.source == source)), "{key}");
    }
    assert!(files > 0);
}

#[test]
fn a_catalog_whose_files_are_of_another_build_says_so() {
    let c = registry().catalog(Some("2025.33230-windows")).unwrap();
    let label = &c.provenance[LABEL];
    assert!(label.contains("\"2025.33230 Windows\" is a label") && label.contains("build 2025.33550"), "{label}");
    assert!(label.contains("td-2025.33230-windows.learned.json"), "{label}");
    // The declarations are those of the files.
    let of = Catalog::load_declared(&registry().file(Some("2025.33550-windows"))).unwrap();
    let own = Catalog::load_declared(&registry().file(Some("2025.33230-windows"))).unwrap();
    assert!(own.classes == of.classes && !of.provenance.contains_key(LABEL));
}
