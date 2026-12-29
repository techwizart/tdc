//! What a running TouchDesigner told about built-in operators, and what becomes of it. The answers here are made up from the catalogs themselves;
//! `tests/bridge/test_learn.py` asks a stand-in for them. Menus are in `menus.rs`, how well something is known and what got lost in `audit.rs`.
use crate::common::answers::sources;
use crate::common::answers::*;
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::custom::Learned;
use tdl::learned::Answers;
use tdl::learning::{Creation, Learning};
use tdl::registry::Registry;
use tdl::resolve::{Contents, Proof, Resolution, State};
use tdl::schema::{Catalog, Cause, Class, Evidence, GENERIC, LABEL, ParKind, Param, Property, Target};

/// Writes a catalog and its sources as `schema learn --write` does.
fn put_files(told: &Answers, declared: &Catalog, at: &std::path::Path) -> Catalog {
    let resolved = ok(told.resolve(declared.clone()));
    ok(tdl::files::publish(&told.files(at, declared, &resolved), true));
    resolved
}

#[test]
fn a_touchdesigner_that_agrees_gives_no_conflict_and_closes_what_the_help_lists() {
    for t in targets() {
        let all: Vec<(String, Learned)> = t.catalog.classes.keys().map(|n| (n.clone(), agrees(t, n))).collect();
        let after = with(t, all);
        assert_eq!(after.contradictions(), vec![], "{}", t.catalog.target());
        assert!(after.learnable().is_empty());
        assert_ne!(after.fingerprint(), t.fingerprint());
        for (n, k) in &t.catalog.classes {
            let new = &after.catalog.classes[n];
            assert_eq!(new.params.keys().collect::<Vec<_>>(), k.params.keys().collect::<Vec<_>>());
            assert_eq!(new.groups, k.groups, "{n}");
            assert_eq!(new.inputs.as_ref().is_some_and(|f| f.evidence.certain()), k.family != "COMP");
            for (p, x) in &k.params {
                let y = &new.params[p];
                assert_eq!(says(new, p), Vec::<String>::new(), "{n}.{p}");
                assert_eq!((&y.ty, y.default.as_ref().map(|d| &d.value)), (&x.ty, x.default.as_ref().map(|d| &d.value)), "{n}.{p}");
                let documented = x.menu.as_ref().is_some_and(|m| !m.is_borrowed());
                let menu = t.catalog.kind(x) == ParKind::Menu;
                // The help of this parameter and TouchDesigner name the same items, and nothing speaks for more of them. A list of other classes is
                // no such source, and a text has none.
                let whole = x.menu.as_ref().is_some_and(|m| fixed(&m.values)) && !rules().grows(n, p);
                assert_eq!(y.menu.as_ref().is_some_and(|m| m.closed), documented && menu && whole, "{n}.{p}");
                if let (Some(a), Some(b)) = (&x.menu, &y.menu) {
                    assert_eq!(a.values, b.values, "{n}.{p}");
                }
            }
        }
        let (a, b) = (t.audit(false), after.audit(false));
        let n = |v: &Value, f: &str, s: &str| v["features"][f][s].as_u64().unwrap();
        for f in ["parameters: menu", "parameters: type", "inputs: number", "outputs: number"] {
            assert_eq!(n(&b, f, "conflicting"), 0, "{f}");
            assert!(n(&b, f, "supported") >= n(&a, f, "supported"), "{f}");
        }
    }
}

#[test]
fn only_harmless_operators_are_made_unasked() {
    for t in targets() {
        let (all, code) = (rules().creations(t), &t.adapters.code);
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
            let reviewed = |p: &str| p == "active" && rules().creation.iter().any(|r| r.except.iter().any(|c| c == n));
            let signs = ["netaddress", "address", "port", "url", "device", "active"];
            for p in signs.iter().filter(|p| k.params.contains_key(p) && !shared(p) && !reviewed(p)) {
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
        let t = &t.clone().with_catalog(c);
        assert!(matches!(rules().creations(t)["futureCHOP"], Creation::Unknown(_)));
        let Creation::Risky(why) = &rules().creations(t)["remoteCHOP"] else { panic!("a network address") };
        assert!(why[0].contains("network") && why[0].contains("localaddress"), "{why:?}");
    }
    // Some say nothing about themselves in their declarations, others only in the name of a reference.
    for t in targets() {
        let all = rules().creations(t);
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
    assert!(Learning::default().creations(&bare).values().all(|c| matches!(c, Creation::Unknown(_))));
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
    // Nobody contradicts it, so it is no conflict.
    assert_eq!((says(&k, "brandnew").len(), k.observed.as_ref().unwrap().added.clone()), (0, vec!["brandnew".to_string()]));
    assert!(!k.params.contains_key("secret") && k.hidden.contains_key("secret"));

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
    assert_eq!(two.iter().map(|f| f.resolution).collect::<Vec<_>>(), [Resolution::Unresolved]);
    let said = diagnostics(
        &t,
        "(let [k (td/constantCHOP :id \"k\") m (td/mathCHOP :id \"m\" :inputs [k] :gain 2.0 :integer \"round\")] (outputs :m m))",
    );
    assert!(said.iter().any(|d| d.starts_with("W326") && d.contains("integer")), "{said:?}");
    // No shipped catalog has one, so this is the only place where it is shown.
    let shown = tdl::show::show(&t, &["mathCHOP".into()], false).0;
    let row = |p: &str| shown.lines().find(|l| l.trim_start().starts_with(&format!("{p} "))).unwrap().contains("read-only");
    assert!(row("integer") && !row("chopop"), "{shown}");
}

/// What TouchDesigner has and does not show stands apart, with everything that is known about it. Nothing says that it still does anything, so no program can set it.
#[test]
fn hidden_parameters_stand_apart_with_what_is_known() {
    let par = |ty: &str, more: Value| {
        let mut v = json!({"type": ty, "label": "Old One", "page": "Old", "style": "Float", "hidden": true});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    };
    let change = |hidden: bool| {
        move |v: &mut Value| {
            for (n, p) in [
                ("oldnum", par("ParInt", json!({"range": [0, 9], "default": 3}))),
                ("oldlocked", par("ParFloat", json!({"read_only": true, "default": 0.5}))),
                ("oldmenu", par("ParMenu", json!({"menu": ["xyz", "Webcam of Ann"], "default": "xyz"}))),
                ("oldpulse", par("ParPulse", json!({"default": false}))),
                ("oldodd", par("ParNobodyKnows", json!({}))),
                ("oldvaries", par("ParInt", json!({"varies": ["type"]}))),
            ] {
                v["params"][n] = p;
                v["params"][n]["hidden"] = json!(hidden);
            }
            // One that is declared as well stays with the others.
            v["params"]["gain"]["hidden"] = json!(hidden);
            v["groups"]["oldnum"] = json!(["oldnum", "oldlocked"]);
        }
    };
    let (plain, was) = asked("mathCHOP", |_| {});
    let (t, k) = asked("mathCHOP", change(true));
    assert_eq!(k.hidden.keys().collect::<Vec<_>>(), ["oldlocked", "oldmenu", "oldnum", "oldpulse"]);
    assert!(k.hidden.values().all(|p| p.hidden && p.label.as_deref() == Some("Old One") && p.page == "Old"));
    let value = |p: &str| k.hidden[p].default.as_ref().map(|d| (d.value.clone(), d.evidence));
    assert_eq!((value("oldnum"), value("oldpulse")), (Some((json!(3), Evidence::Observed)), None));
    assert_eq!((k.hidden["oldnum"].range.as_ref().unwrap().value.clone(), k.hidden["oldnum"].read_only), (json!([0, 9]), false));
    assert!(k.hidden["oldlocked"].read_only && k.hidden["oldlocked"].group.as_deref() == Some("oldnum"));
    // The privacy filter holds here too, and what nobody can judge is only counted.
    assert_eq!(k.hidden["oldmenu"].filtered, ["menu"]);
    assert!(!json!(k).to_string().contains("Webcam"));
    assert_eq!((k.observed.as_ref().unwrap().left_out, &k.observed.as_ref().unwrap().added), (2, &vec![]));
    // The others are the same but for the one that is hidden.
    let mut shown = k.params.clone();
    assert!(std::mem::take(&mut shown.get_mut("gain").unwrap().hidden));
    assert_eq!((shown, &k.groups), (was.params.clone(), &was.groups));
    // Nothing of it decides about a program, so no lock changes. The comparison names it all the same.
    let d = tdl::schema::Differences::between(&plain.catalog, &t.catalog);
    let of =
        |d: &tdl::schema::Differences| d.changes.iter().filter_map(|c| Some((c.param.clone()?, json!(c.what)))).collect::<BTreeMap<_, _>>();
    let names = ["gain", "oldlocked", "oldmenu", "oldnum", "oldpulse"];
    assert_eq!(of(&d), names.iter().map(|n| (n.to_string(), json!("hidden"))).collect());
    assert_eq!((d.catalog_changed, d.compatibility_review_required, plain.fingerprint()), (false, false, t.fingerprint()));
    // One that TouchDesigner shows again counts.
    let (again, _) = asked("mathCHOP", change(false));
    let d = tdl::schema::Differences::between(&t.catalog, &again.catalog);
    assert!(d.catalog_changed && again.fingerprint() != t.fingerprint());
    assert_eq!(
        d.changes.iter().filter(|c| c.param.as_deref() == Some("oldnum")).map(|c| json!(c.what)).collect::<Vec<_>>(),
        ["added", "hidden"]
    );
    // A program is told why, and a wrong name leads nobody there.
    let math = |t: &Target, more: &str| {
        diagnostics(t, &format!("(let [k (td/constantCHOP :id \"k\") m (td/mathCHOP :id \"m\" :inputs [k] {more})] (outputs :m m))"))
    };
    assert!(math(&t, ":oldnum 3")[0].starts_with("E302 mathCHOP.oldnum is hidden in TouchDesigner"));
    assert!(math(&t, ":oldnumm 3")[0].starts_with("E302 mathCHOP has no parameter"));
    assert_eq!(math(&t, ":gain 2.0"), math(&plain, ":gain 2.0"));
    assert!(math(&again, ":oldnum 3").is_empty(), "{:?}", math(&again, ":oldnum 3"));
    let (short, long) = (tdl::show::show(&t, &["mathCHOP".into()], false).0, tdl::show::show(&t, &["mathCHOP".into()], true).0);
    assert!(
        !short.contains("oldnum") && long.contains("hidden in TouchDesigner, no program can set them: oldlocked oldmenu oldnum oldpulse")
    );
    // What a new operator has of each one.
    let status = |t: &Target, p: &str| {
        let k = &t.catalog.classes["mathCHOP"];
        let s = t.status("mathCHOP", k.params.get(p).or(k.hidden.get(p)).unwrap());
        assert_eq!(s["disabled"], Value::Null);
        ["present", "hidden", "read_only"].map(|f| s[f].as_bool())
    };
    assert_eq!(status(&t, "oldnum"), [Some(true), Some(true), Some(false)]);
    assert_eq!(status(&t, "oldlocked"), [Some(true), Some(true), Some(true)]);
    assert_eq!(status(&t, "integer"), [Some(true), Some(false), Some(false)]);
    assert_eq!(status(declared(None), "gain"), [None; 3]);
    let (gone, _) = asked("mathCHOP", |v| drop(v["params"].as_object_mut().unwrap().remove("gain")));
    assert_eq!(status(&gone, "gain"), [Some(false), None, None]);
}

/// The catalog of the build that was asked keeps everything about hidden parameters that its answers have.
#[test]
fn the_shipped_catalog_loses_no_hidden_parameter() {
    let (t, answers) = real();
    let mut n = 0;
    for (class, told) in &answers.classes {
        let k = &t.catalog.classes[class];
        for (name, x) in told.params.iter().filter(|x| x.1.hidden) {
            let p = k.hidden.get(name).or(k.params.get(name)).unwrap_or_else(|| panic!("{class}.{name}"));
            n += 1;
            assert!(p.hidden && p.read_only == x.read_only, "{class}.{name}");
            assert_eq!((&p.dynamic.contains(&"default".into()), &p.filtered), (&x.varies.contains(&"default".into()), &x.filtered));
            let pulse = t.catalog.kind(p) == ParKind::Pulse;
            assert_eq!(p.default.is_some(), !x.default.is_null() && !pulse, "{class}.{name}");
            assert!(x.menu.is_none() || p.menu.is_some(), "{class}.{name}");
            assert!(x.range.is_none() || p.range.is_some(), "{class}.{name}");
        }
        assert!(k.hidden.keys().all(|p| !BTreeMap::contains_key(&k.params, p) && told.params[p].hidden), "{class}");
    }
    assert!(n > 0 && t.catalog.classes.values().all(|k| k.observed.as_ref().is_none_or(|o| o.left_out == 0)), "{n}");
    let d = tempfile::tempdir().unwrap();
    let s = root().join("schemas");
    let see = |more: &[&str]| -> Value {
        let (code, out) = run_tdl(
            d.path(),
            &[&["schema", "inspect"], more, &["--catalog", "2025.33230-windows", "--schemas", s.to_str().unwrap()]].concat(),
        );
        assert_eq!(code, 0, "{out}");
        serde_json::from_str(&out).unwrap()
    };
    let v = see(&["addTOP", "parmcolorspace"]);
    assert_eq!(v["status"], json!({"present": true, "hidden": true, "read_only": false, "disabled": null, "programs_can_set_it": false}));
    assert_eq!(
        (&v["kind"], &v["default"]["value"], &v["help"]["label"]),
        (&json!("Menu"), &json!("srgb"), &json!("Parameter Color Space"))
    );
    assert!(v["declared"]["menu"]["values"].as_array().unwrap().len() > 5);
    let both = |v: Value| [v["status"]["hidden"].clone(), v["status"]["programs_can_set_it"].clone()];
    assert_eq!(
        (both(see(&["handleCOMP", "tx"])), both(see(&["addTOP", "format"]))),
        ([json!(true), json!(true)], [json!(false), json!(true)])
    );
    // A heading has no answer.
    assert_eq!(see(&["mathmixPOP", "comb0summary"])["status"]["present"], Value::Null);
    assert_eq!(see(&["addTOP"])["declared"]["hidden"], json!(["parmcolorspace", "parmreferencewhite"]));
}

/// TouchDesigner says how many wires a class takes without an operator of it. An answer about the operator itself counts more, and no list takes a number away.
#[test]
fn counted_inputs_belong_to_every_class_and_to_one_build() {
    let t = declared(None);
    let mut a = Answers::new(&t.catalog, false);
    a.counted = BTreeMap::from([
        ("mathCHOP".into(), [1, 7]),
        ("nullCHOP".into(), [1, 1]),
        ("baseCOMP".into(), [0, 1]),
        ("noSuchCHOP".into(), [0, 1]),
    ]);
    let mut told = agrees(t, "mathCHOP");
    (told.min_inputs, told.max_inputs) = (1, 9999);
    a.note(rules(), &t.catalog, "mathCHOP", told);
    let c = ok(a.resolve(t.catalog.clone()));
    let inputs = |n: &str| c.classes[n].inputs.as_ref().map(|f| (f.value, f.evidence));
    assert_eq!((inputs("mathCHOP"), inputs("nullCHOP")), (Some(([1, 9999], Evidence::Observed)), Some(([1, 1], Evidence::Observed))));
    assert_eq!((inputs("baseCOMP"), c.classes["nullCHOP"].observed.is_none()), (None, true));
    // Later answers add to them, also when they come from a bridge that does not count.
    let mut all = a.clone();
    ok(all.take(&Answers::new(&t.catalog, false), |_| true));
    assert_eq!(
        (
            &all.counted,
            ok(Answers::load(&{
                let d = tempfile::tempdir().unwrap().keep().join("x.json");
                std::fs::write(&d, a.to_json()).unwrap();
                d
            }))
        ),
        (&a.counted, a.clone())
    );
    let other = targets().iter().find(|x| x.catalog.build != t.catalog.build).unwrap();
    assert_eq!(code(a.resolve(other.catalog.clone())), "E401");
}

/// A sign for a tab looks like a path and names nothing.
#[test]
fn a_sign_for_a_tab_is_no_path() {
    let of = |d: &str| {
        let (_, k) = asked("mergeDAT", |v| v["params"]["spacer"]["default"] = json!(d));
        (k.params["spacer"].default.as_ref().map(|d| d.value.clone()), k.params["spacer"].filtered.clone())
    };
    assert_eq!((of("\\t"), of("\\n")), ((Some(json!("\\t")), vec![]), (Some(json!("\\n")), vec![])));
    for private in ["C:\\temp", "\\\\server", "\\table", "/home/ann"] {
        assert_eq!(of(private), (None, vec!["default".to_string()]), "{private}");
    }
}

/// `active` turns a device on, except where somebody reviewed that it only keeps or converts what comes in. Every other reason still counts there.
#[test]
fn a_reviewed_exception_is_only_about_its_own_reason() {
    let rules = rules();
    let excepted: Vec<&String> = rules.creation.iter().flat_map(|r| &r.except).collect();
    assert!(!excepted.is_empty());
    for t in targets() {
        let all = rules.creations(t);
        let mut strict = rules.clone();
        strict.creation.iter_mut().for_each(|r| r.except.clear());
        let before = strict.creations(t);
        for (n, c) in &all {
            if excepted.iter().any(|x| x == n) {
                assert!(!matches!(c, Creation::Risky(_)), "{n}: {c:?}");
            } else {
                assert_eq!(c, &before[n], "{n}");
            }
        }
    }
    // With a file as well it stays a question.
    let t = declared(None);
    let mut c = t.catalog.clone();
    let file = Param { ty: "ParFile".into(), page: "Cache".into(), ..Param::default() };
    c.classes.get_mut(excepted[0].as_str()).unwrap().params.insert("other".into(), file);
    let t = t.clone().with_catalog(c);
    assert!(matches!(&rules.creations(&t)[excepted[0].as_str()], Creation::Risky(why) if why.len() == 1 && why[0].contains("file")));
}

#[test]
fn numbers_of_connectors_find_mistakes_offline() {
    let body = |more: &str| format!("(let [a (td/rampTOP :id \"a\") b (td/nullTOP :id \"b\" :inputs [{more}])] (outputs :b b))");
    let bare = declared(None);
    assert!(!diagnostics(bare, &body("(port a 1)")).iter().any(|d| d.starts_with("E320")));
    let (t, _) = asked("rampTOP", |v| (v["outputs"], v["max_inputs"]) = (json!(1), json!(0)));
    assert!(diagnostics(&t, &body("(port a 1)"))[0].starts_with("E320"));
    assert_eq!(t.takes("rampTOP").map(|k| (k.most, k.certain)), Some((0, true)));
    // A component has the connectors that its contents give it, so a new one says nothing about the class.
    let (t, k) = asked("baseCOMP", |v| (v["outputs"], v["max_inputs"]) = (json!(0), json!(0)));
    assert_eq!((k.inputs, t.outputs("baseCOMP"), t.takes("baseCOMP")), (None, None, None));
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
        order.iter().for_each(|n| x.note(rules(), &t.catalog, n, agrees(t, n)));
        x
    };
    let told = file(&["mathCHOP", "nullCHOP"]);
    assert_eq!(told.to_json(), file(&["nullCHOP", "mathCHOP"]).to_json());

    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("td-x.json");
    put_files(&told, &t.catalog, &catalog);
    let got = ok(Catalog::load(&catalog));
    let seen: BTreeSet<&str> = got.classes.iter().filter(|k| k.1.observed.is_some()).map(|k| k.0.as_str()).collect();
    assert_eq!(seen, BTreeSet::from(["mathCHOP", "nullCHOP"]));
    assert_eq!(ok(Catalog::load_declared(&catalog)), t.catalog);
    // Answers about another build, and a file that is none.
    let other = file(&["mathCHOP"]).to_json().replace(&t.catalog.build, "2099.1");
    for text in [other.as_str(), "{}", "nonsense"] {
        std::fs::write(Answers::place(&catalog), text).unwrap();
        let used = Answers::beside(&catalog).and_then(|a| a.unwrap().resolve(ok(Catalog::load_declared(&catalog))));
        assert_eq!(code(used), "E401", "{text:.20}");
        // Whoever only uses the catalog reads no source.
        assert!(ok(Catalog::load(&catalog)) == got, "{text:.20}");
    }
    // Neither does it matter which sources are there.
    std::fs::remove_file(Catalog::declared_place(&catalog)).unwrap();
    assert!(ok(Catalog::load(&catalog)) == got);
}

#[test]
fn a_new_project_takes_the_answers_along() {
    let d = tempfile::tempdir().unwrap();
    let schemas = d.path().join("schemas");
    copy_dir(&root().join("schemas"), &schemas);
    let t = declared(None);
    let mut a = Answers::new(&t.catalog, false);
    a.note(rules(), &t.catalog, "mathCHOP", agrees(t, "mathCHOP"));
    let resolved = put_files(&a, &t.catalog, &Registry::open(&schemas).unwrap().file(None));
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
    // The project has the sources too, so it can go on from there, and it needs none of them to work.
    let own = d.path().join(format!("fresh/catalog/catalog-{key}.json"));
    assert!(ok(Catalog::load(&own)) == resolved && ok(Catalog::load_declared(&own)) == t.catalog);
    assert!(ok(Answers::beside(&own)) == Some(a));
    std::fs::remove_file(Answers::place(&own)).unwrap();
    std::fs::remove_file(Catalog::declared_place(&own)).unwrap();
    assert_eq!(run_tdl(&d.path().join("fresh"), &["schema", "inspect", "mathCHOP", "chopop", "--schemas", s]), (0, out));
}

#[test]
fn every_shipped_catalog_is_what_follows_from_its_sources() {
    let r = registry();
    for key in r.keys().unwrap() {
        let file = r.file(Some(&key));
        let declared = ok(Catalog::load_declared(&file));
        let made = match ok(Answers::beside(&file)) {
            Some(a) => ok(a.resolve(declared)),
            None => declared,
        };
        assert!(made.to_json() == std::fs::read_to_string(&file).unwrap(), "{key}: publish it again with `tdl schema learn CLASS --write`");
        // Nothing gets lost on the way through the file: neither a cause nor a number.
        assert!(ok(Catalog::load(&file)) == made, "{key}");
    }
}

/// A write that stops after any of its files leaves the old catalog in use. The same command finishes it, and TouchDesigner is not asked again.
#[test]
fn an_interrupted_write_leaves_a_whole_catalog_and_is_finished_later() {
    let (d, file, files) = with_one_answer();
    assert_eq!(files.last().unwrap().0, file);
    assert_eq!(sources(&d)["state"], "not_needed");
    for (p, text) in &files[..files.len() - 1] {
        std::fs::write(p, text).unwrap();
        assert!(ok(Catalog::load(&file)) == declared(None).catalog);
    }
    at(&d, 0, &["check"]);
    assert_eq!(sources(&d)["state"], "differs");
    let v = at(&d, 0, &["schema", "learn", "mathCHOP", "--write"]);
    assert_eq!((&v["asked"], v["changes"] != json!({})), (&json!(0), true));
    assert!(std::fs::read(&file).unwrap() == files.last().unwrap().1);
    assert_eq!(sources(&d)["state"], "consistent");
    assert!(at(&d, 0, &["schema", "learn", "mathCHOP", "--write"]).get("written").is_none(), "now there is nothing left to do");
}

/// A catalog that holds answers works alone. Nobody claims then that it follows from its sources, and nobody puts something else in its place.
#[test]
fn a_catalog_without_its_sources_works_and_is_never_replaced() {
    let (d, file, files) = with_one_answer();
    let [declared, told, catalog] = &files[..] else { panic!() };
    for there in [vec![catalog], vec![catalog, declared], vec![catalog, told]] {
        files.iter().for_each(|f| drop(std::fs::remove_file(&f.0)));
        there.iter().for_each(|f| std::fs::write(&f.0, &f.1).unwrap());
        let audit = at(&d, 0, &["schema", "audit"])["learning"].clone();
        assert_eq!((&audit["sources"]["state"], &audit["answers_in_use"]), (&json!("missing"), &json!(1)));
        for f in [declared, told] {
            let name = f.0.file_name().unwrap().to_str().unwrap();
            assert_eq!(audit["sources"]["why"].as_str().unwrap().contains(name), !there.contains(&f), "{audit}");
        }
        assert_eq!(audit["next"], audit["sources"]["repair"]);
        // Refused before a TouchDesigner is asked, which does not even run.
        let said = at(&d, 4, &["schema", "learn", "nullCHOP", "--write"])["diagnostics"][0].clone();
        assert_eq!((&said["code"], &said["message"]), (&json!("E401"), &audit["sources"]["why"]));
        files.iter().for_each(|f| assert_eq!(f.0.is_file(), there.contains(&f)));
        assert!(std::fs::read(&file).unwrap() == catalog.1);
        // A new project gets what is there.
        let new = [
            "new",
            "fresh",
            "http://127.0.0.1:9/mcp",
            "--catalog",
            file.file_stem().unwrap().to_str().unwrap().strip_prefix("td-").unwrap(),
        ];
        // The texts of the help go along as well, but only who generated them has them.
        let written = at(&d, 0, &new)["written"].to_string();
        assert_eq!(written.matches("catalog/catalog-").count() - written.matches(".help.json").count(), there.len());
        std::fs::remove_dir_all(d.path().join("fresh")).unwrap();
    }
}

#[test]
fn sources_that_cannot_be_used_are_named_and_older_answers_are_taken_in() {
    let (d, file, files) = with_one_answer();
    files.iter().for_each(|f| std::fs::write(&f.0, &f.1).unwrap());
    let [declared, told, catalog] = &files[..] else { panic!() };
    for (p, text) in
        [(&told.0, "nonsense"), (&told.0, "{}"), (&declared.0, "nonsense"), (&declared.0, std::str::from_utf8(&catalog.1).unwrap())]
    {
        let was = std::fs::read(p).unwrap();
        std::fs::write(p, text).unwrap();
        assert!(ok(Catalog::load(&file)).to_json().as_bytes() == catalog.1);
        let s = sources(&d);
        assert_eq!((&s["state"], s["repair"].as_str().unwrap().is_empty()), (&json!("unusable"), false), "{s}");
        std::fs::write(p, was).unwrap();
    }
    assert_eq!(sources(&d)["state"], "consistent");
    // An earlier version kept the answers beside the bare declarations and joined them at each start.
    std::fs::rename(&declared.0, &file).unwrap();
    assert_eq!(sources(&d)["state"], "differs");
    assert_eq!(at(&d, 0, &["schema", "learn", "mathCHOP", "--write"])["asked"], 0);
    files.iter().for_each(|f| assert!(std::fs::read(&f.0).unwrap() == f.1, "{}", f.0.display()));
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
    assert_eq!(c.observed.as_ref().unwrap().added, ["notdeclared"]);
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

#[test]
fn shipped_answers_hold_facts_about_operators_and_nothing_about_a_computer() {
    for bad in ["C:/x", "C:\\x", "\\table", "\\t\\x", "/home/x", "see ~/x", "10.0.0.7", "DESKTOP-1AB2", "x@y.org", "http://x"] {
        assert!(private(bad), "{bad}");
    }
    let r = registry();
    // The rules alone, as if nobody had accepted anything yet.
    let bare = ok(Learning::parse(&read("schemas/learning.json")));
    let mut files = 0;
    for key in r.keys().unwrap() {
        let file = r.file(Some(&key));
        let Some(a) = ok(Answers::beside(&file)) else { continue };
        files += 1;
        let t = declared(Some(&key));
        assert!(!a.modeled && a.failed.is_empty() && a.silent.is_empty() && a.classes.len() > 100, "{key}");
        // Judged again from the declarations of this catalog, it is the same file to the byte.
        let mut again = Answers { counted: a.counted.clone(), ..Answers::new(&t.catalog, false) };
        assert!(a.counted.keys().all(|n| t.catalog.classes.contains_key(n)), "{key}: a plugin of one computer");
        for (n, k) in &a.classes {
            again.note(rules(), &t.catalog, n, k.clone());
        }
        assert!(again.to_json() == std::fs::read_to_string(Answers::place(&file)).unwrap(), "{key}: the rules would write another file");
        // These would be gone without the review, because the help does not have them. The number is fixed on purpose: a person reads each new one before it changes.
        let mut help = Answers::new(&t.catalog, false);
        a.classes.iter().for_each(|(n, k)| help.note(&bare, &t.catalog, n, k.clone()));
        let of = |a: &Answers| a.classes.iter().flat_map(|(n, k)| texts(n, k)).collect::<BTreeSet<_>>();
        let read = &of(&a) - &of(&help);
        assert_eq!((read.len(), &tdl::canon::digest(&json!(read))[..12]), (2320, "c09d3aa34caa"), "{key}");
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
fn every_shipped_catalog_is_made_from_the_files_of_its_own_build() {
    // What a label looks like is tested in `upgrade::a_folder_that_does_not_say_what_it_is_needs_an_option`.
    for key in registry().keys().unwrap() {
        let c = registry().catalog(Some(&key)).unwrap();
        assert!(!c.provenance.contains_key(LABEL), "{key}: {}", c.provenance[LABEL]);
    }
}

#[test]
fn an_answer_replaces_what_the_help_says() {
    for (field, name, old, told) in [
        ("default", "gain", json!(2.0), json!(3.0)),
        ("range", "gain", json!([0.0, 1.0]), json!([0.0, null])),
        ("menu", "chopop", json!(["off", "documented"]), json!(["off", "add"])),
    ] {
        let (t, p) = known("mathCHOP", name, field, old, told.clone());
        let now = match field {
            "default" => json!(p.default.as_ref().unwrap().value),
            "range" => json!(p.range.as_ref().unwrap().value),
            _ => json!(p.menu.as_ref().unwrap().values),
        };
        assert_eq!(now, told, "{field}");
        // The other value is on record, once, and settled.
        let says: Vec<_> = found(&t, "mathCHOP", name).into_iter().filter(|f| !f.1.is_empty()).collect();
        assert_eq!(says.iter().map(|f| f.0).collect::<Vec<_>>(), [Resolution::Confirmed], "{field}");
        // The help of this build has conflicting menus of its own.
        let row = |t: &Target| t.coverage()[format!("{field}s")]["conflicting"].clone();
        assert_eq!(row(&t), row(declared(None)), "{field}");
    }
}

#[test]
fn numbers_are_compared_with_the_precision_of_their_parameter() {
    let (t, _) = real();
    let p = &t.catalog.classes["nvidiaupscalerTOP"].params["strength"];
    let d = p.default.as_ref().unwrap();
    assert_eq!((&d.value, d.evidence, p.conflicts.len()), (&json!(0.4), Evidence::Observed, 0));
    let agree = |class: &str, name: &str, a: Value, b: Value| known(class, name, "default", a, b).1.conflicts.is_empty();
    assert!(agree("mathCHOP", "gain", json!(0.4), json!(0.4000000059604645)));
    assert!(agree("mathCHOP", "gain", json!(0.4000000059604645), json!(0.4)));
    assert!(!agree("mathCHOP", "gain", json!(0.4), json!(0.4000001)));
    assert!(!agree("mathCHOP", "gain", json!(0.4), json!(0.41)));
    // A whole number is never rounded.
    let whole = |b: u64| agree("constantTOP", "resolutionw", json!(16777217), json!(b));
    assert_eq!(declared(None).catalog.kind(&declared(None).catalog.classes["constantTOP"].params["resolutionw"]), ParKind::Int);
    assert!(whole(16777217) && !whole(16777216));
    let ends = |b: Value| known("mathCHOP", "gain", "range", json!([0.1, 0.4]), b).1.conflicts.is_empty();
    assert!(ends(json!([0.10000000149011612, 0.4000000059604645])) && !ends(json!([0.1, null])));
}

#[test]
fn lines_are_those_of_the_parameter_window() {
    let (t, answers) = real();
    let of = |c: &str, g: &str| t.catalog.classes[c].groups.get(g).cloned().unwrap_or_default();
    assert_eq!(
        (of("addTOP", "t"), of("addTOP", "p")),
        (vec!["tx".into(), "ty".into(), "tunit".into()], vec!["px".into(), "py".into(), "punit".into()])
    );
    // One that only shares a member gives way as a whole.
    assert_eq!((of("boxSOP", "dodivs"), of("boxSOP", "divs")), (vec!["dodivs".into(), "divsx".into()], Vec::<String>::new()));
    let group = |p: &str| t.catalog.classes["boxSOP"].params[p].group.clone();
    assert_eq!((group("divsx"), group("divsy")), (Some("dodivs".into()), None));
    let rows = found(t, "addTOP", "tx");
    assert!(rows.iter().any(|r| r.0 == Resolution::Confirmed && r.1.contains("tx, ty, tunit") && r.1.ends_with("t: tx, ty")), "{rows:?}");
    for (n, k) in &answers.classes {
        let c = &t.catalog.classes[n];
        for (g, all) in k.groups.iter().filter(|(_, all)| all.iter().all(|m| BTreeMap::contains_key(&c.params, m))) {
            assert!(c.groups.values().any(|x| x.len() == all.len() && all.iter().all(|m| x.contains(m))), "{n} {g}");
        }
        for (p, x) in &c.params {
            assert!(x.group.as_ref().is_none_or(|g| c.groups.get(g).is_none_or(|all| all.contains(p))), "{n}.{p}");
            assert!(c.groups.values().filter(|all| all.contains(p)).count() <= 1, "{n}.{p} stands in two lines");
        }
    }
    // The unit still belongs to the numbers beside it, and not to itself.
    let shown = tdl::show::show(t, &["addTOP".into()], true).0;
    assert!(shown.lines().any(|l| l.trim_start().starts_with("tx ty") && l.contains("unit: tunit")), "{shown}");
    assert!(!shown.lines().any(|l| l.trim_start().starts_with("tunit") && l.contains("unit: tunit")), "{shown}");
}

#[test]
fn a_parameter_that_only_touchdesigner_names_is_news_and_no_conflict() {
    let (t, _) = real();
    let bare = &declared(Some(REAL)).catalog;
    let mut n = 0;
    for (class, k) in &t.catalog.classes {
        let new: Vec<&String> = k.params.keys().filter(|p| !BTreeMap::contains_key(&bare.classes[class].params, *p)).collect();
        assert_eq!(new, k.observed.as_ref().map_or(vec![], |o| o.added.iter().collect()), "{class}");
        for p in new {
            n += 1;
            assert_eq!(found(t, class, p), [(Resolution::Added, String::new())], "{class}.{p}");
        }
    }
    assert!(n > 0 && n == t.conflicts(false)["added"].as_array().unwrap().len());
    assert!(BTreeMap::contains_key(&t.catalog.classes["nullPOP"].params, "bypass"));
    // One that does contradict a declaration is new and a conflict.
    let (t, _) = asked("mathCHOP", |v| {
        v["params"]["brandnew"] = json!({"type": "ParInt", "label": "Brand New", "page": "New", "style": "Int", "sequence": "gain"});
    });
    let rows = found(&t, "mathCHOP", "brandnew");
    assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [Resolution::Added, Resolution::Unresolved], "{rows:?}");
}

/// What somebody reviewed about contents and connectors of components agrees with the answers, and a loop needs the wire that a Feedback TOP asks for.
#[test]
fn contracts_agree_with_the_inputs_that_were_counted() {
    let (t, _) = real();
    assert_eq!(t.contradictions(), vec![]);
    // Objects hang under each other, and one kind of them has no connectors for it, whatever its family says.
    let hangs = |t: &Target, class: &str, above| t.stands_under(class, above) == tdl::resolve::Fit::Yes;
    for t in targets() {
        assert!(hangs(t, "forceCOMP", None) && hangs(t, "forceCOMP", Some("nullCOMP")));
        assert!(!hangs(t, "constraintCOMP", None) && !hangs(t, "forceCOMP", Some("constraintCOMP")));
    }
    for t in targets() {
        let loops = |inputs: &str| {
            let text = format!(
                "(let [s (td/constantTOP :id \"s\")] (outputs :v (rec [[m TOP] (td/levelTOP :id \"m\" :inputs [f]) [f TOP] (td/feedbackTOP :id \"f\" {inputs} :top (ref m))] m) :s s))"
            );
            diagnostics(t, &text).into_iter().filter(|d| d.contains("feedbackTOP needs at least 1 wire(s)")).collect::<Vec<_>>()
        };
        // An error where this build told it, a warning where another one did.
        let code = if t.takes("feedbackTOP").unwrap().certain { "E320" } else { "W312" };
        assert!(loops("")[0].starts_with(code) && loops(":inputs [s]").is_empty(), "{}", t.catalog.target());
    }
}

#[test]
fn merging_again_changes_nothing() {
    let (t, answers) = real();
    let bare = &declared(Some(REAL)).catalog;
    let once = ok(answers.resolve(bare.clone()));
    assert!(once == t.catalog && once.to_json() == ok(answers.resolve(bare.clone())).to_json());
    // Noted one by one, in the other order.
    let mut other = Answers { counted: answers.counted.clone(), ..Answers::new(bare, false) };
    answers.classes.iter().rev().for_each(|(n, k)| other.note(rules(), bare, n, k.clone()));
    assert!(ok(other.resolve(bare.clone())) == once);
}

/// Declarations and all answers decide, and nothing that followed from earlier answers.
#[test]
fn a_replaced_answer_leaves_nothing_behind() {
    let t = declared(None);
    let bare = &t.catalog;
    // Four parameters of one operator and four of another one have a type that no file defines.
    let of = |class: &str, params: [&str; 4], ty: &str| {
        let mut v = json!(agrees(t, class));
        params.iter().for_each(|p| v["params"][p] = json!({"type": ty, "label": "x", "page": "x", "style": "", "default": 1}));
        let mut a = Answers::new(bare, false);
        a.note(rules(), bare, class, serde_json::from_value(v).unwrap());
        a
    };
    let borders = |ty| of("layoutTOP", ["borderl", "borderr", "borderb", "bordert"], ty);
    let margins = |ty| of("containerCOMP", ["marginl", "marginr", "marginb", "margint"], ty);
    let all = |list: &[&Answers]| {
        let mut a = Answers::new(bare, false);
        list.iter().for_each(|x| ok(a.take(x, |_| true)));
        ok(a.resolve(bare.clone()))
    };
    let (float, int) = (borders("ParFloat"), borders("ParInt"));
    assert_eq!((&all(&[&float]).types["ParLRBT"][..], &all(&[&int]).types["ParLRBT"][..]), ("Par['float']", "Par['int']"));
    // A new answer in place of the old one is the same as if there had never been another.
    let now = all(&[&float, &int]);
    assert!(now == all(&[&int]) && now.fingerprint() == all(&[&int]).fingerprint());
    assert!(now.classes["layoutTOP"].params.values().all(|p| p.conflicts.iter().all(|c| !matches!(c.cause, Cause::Told(..)))));
    // The order in which operators were asked does not matter, also where they do not agree. Then the type has no meaning again.
    let split = all(&[&margins("ParFloat"), &int]);
    assert!(split == all(&[&int, &margins("ParFloat")]) && !split.types.contains_key("ParLRBT"));
    assert!(!split.provenance.contains_key("type ParLRBT"));
    // Without answers there are only the declarations, and a catalog that holds conclusions is no place to start from.
    assert!(all(&[]) == *bare);
    assert_eq!(code(int.resolve(now)), "E401");
}

#[test]
fn answers_of_an_older_form_are_refused_with_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("td-x.learned.json");
    std::fs::write(&file, real().1.to_json().replacen("tdl.learned/2", "tdl.learned/1", 1)).unwrap();
    let d = Answers::load(&file).unwrap_err();
    assert!(d.code == "E401" && d.message.contains("tdl.learned/1") && d.fixes[0].message.contains("tdl schema learn"), "{d:?}");
}

/// Parameters whose value type is not known, by the type that the interface files write.
fn untyped(t: &Target) -> BTreeMap<&str, Vec<String>> {
    let mut out: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    params(t)
        .filter(|x| t.catalog.kind(x.2) == ParKind::Unknown)
        .for_each(|(n, p, x)| out.entry(&x.ty).or_default().push(format!("{n}.{p}")));
    out
}

#[test]
fn one_declared_type_name_is_one_type_in_every_answer() {
    let (_, answers) = real();
    let bare = &declared(Some(REAL)).catalog;
    let mut said: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (n, k) in &answers.classes {
        for (p, x) in &k.params {
            if let Some(d) = BTreeMap::get(&bare.classes[n].params, p) {
                said.entry(&d.ty).or_default().insert(&x.ty);
            }
        }
    }
    // This is what the rule rests on. The base class is left out of it: what it says is that nobody named a type.
    assert!(said.len() > 20 && said.iter().all(|(ty, told)| *ty == GENERIC || told.len() == 1), "{said:?}");
}

#[test]
fn a_type_that_no_file_defines_gets_its_meaning_from_the_answers() {
    let (t, _) = real();
    let was = untyped(declared(Some(REAL)));
    assert_eq!(was.keys().copied().collect::<Vec<_>>(), [GENERIC, "ParLRBT"]);
    // The answers name those of two operators. A running 2025.33230 has the style LRBT and a float for the others as well, which was read from the
    // panels of its own windows.
    assert!(was["ParLRBT"].len() > 2);
    for name in &was["ParLRBT"] {
        let (class, p) = name.split_once('.').unwrap();
        let x = &t.catalog.classes[class].params[p];
        assert_eq!((t.catalog.kind(x), t.state(class, p, x, Property::Type)), (ParKind::Float, State::Known), "{name}");
    }
    assert!(t.catalog.provenance["type ParLRBT"].ends_with("says ParFloat"));
    // What only the base class describes is known where TouchDesigner was asked about this very parameter, and nowhere else.
    let left = untyped(t);
    assert_eq!(left.keys().copied().collect::<Vec<_>>(), [GENERIC]);
    for name in &was[GENERIC] {
        let (class, _) = name.split_once('.').unwrap();
        assert_eq!(left[GENERIC].contains(name), t.catalog.classes[class].observed.is_none(), "{name}");
    }
    // The one that is left belongs to an operator that this TouchDesigner cannot make any more.
    assert_eq!(left[GENERIC], ["fontSOP.italic"]);
    let note = t.audit(false)["features"]["parameters: type"]["note"].as_str().unwrap().to_string();
    assert!(note.contains(&format!("{} are declared as `Par` alone", left[GENERIC].len())) && !note.contains("ParLRBT"), "{note}");
    // The compiler checks the value now.
    let said = |t: &Target, v: &str| diagnostics(t, &format!("(outputs :g (td/graphCOMP :id \"g\" :marginl {v}))"));
    assert!(!said(t, "4.0").iter().any(|d| d.contains("marginl")), "{:?}", said(t, "4.0"));
    assert!(said(t, "\"wide\"").iter().any(|d| d.starts_with("E210")), "{:?}", said(t, "\"wide\""));
    assert!(said(declared(Some(REAL)), "4.0").iter().any(|d| d.starts_with("W312")));
}

#[test]
fn answers_that_do_not_agree_or_say_too_little_define_no_type() {
    let t = declared(None);
    let told = |types: [&str; 4], varies: &[&str]| {
        let mut v = json!(agrees(t, "layoutTOP"));
        for (p, ty) in ["borderl", "borderr", "borderb", "bordert"].into_iter().zip(types) {
            v["params"][p] = json!({"type": ty, "label": "Border", "page": "Layout", "style": "", "varies": varies});
        }
        with(t, [("layoutTOP".to_string(), serde_json::from_value::<Learned>(v).unwrap())])
    };
    let kind = |t: &Target, class: &str, p: &str| t.catalog.kind(&t.catalog.classes[class].params[p]);
    let same = told(["ParInt"; 4], &[]);
    // It is what TouchDesigner says, whatever that is.
    assert_eq!((kind(&same, "layoutTOP", "borderl"), kind(&same, "textCOMP", "marginl")), (ParKind::Int, ParKind::Int));
    // Two answers: each holds for its own parameter.
    let split = told(["ParInt", "ParFloat", "ParFloat", "ParFloat"], &[]);
    assert_eq!((kind(&split, "layoutTOP", "borderl"), kind(&split, "layoutTOP", "borderr")), (ParKind::Int, ParKind::Float));
    assert_eq!((kind(&split, "textCOMP", "marginl"), split.catalog.types.contains_key("ParLRBT")), (ParKind::Unknown, false));
    // Python can be anything, a menu is more than the text that it holds, and a parameter that only one operator had says nothing.
    for other in [told(["ParPython"; 4], &[]), told(["ParMenu"; 4], &[]), told(["ParFloat"; 4], &["parameter"])] {
        assert_eq!(kind(&other, "textCOMP", "marginl"), ParKind::Unknown);
    }
    // An answer about one parameter that is only `Par` says nothing about the next one.
    let mut v = json!(agrees(t, "addTOP"));
    v["params"]["r"]["type"] = json!("ParFloat");
    let one = with(t, [("addTOP".to_string(), serde_json::from_value::<Learned>(v).unwrap())]);
    assert_eq!((kind(&one, "addTOP", "r"), kind(&one, "crossTOP", "r")), (ParKind::Float, ParKind::Unknown));
    assert!(!one.catalog.types.contains_key(GENERIC));
}

#[test]
fn every_shipped_catalog_says_why_a_type_is_not_known() {
    let of = |t: &Target| untyped(t).into_iter().map(|(ty, all)| (ty.to_string(), all)).collect::<BTreeMap<_, _>>();
    let all: Vec<_> = targets().iter().map(of).collect();
    for (t, by) in targets().iter().zip(&all) {
        // Every other type that a parameter has is defined in the files of the same installation.
        assert!(by.keys().all(|ty| ty == GENERIC || !t.catalog.types.contains_key(ty)), "{by:?}");
        assert_eq!(params(t).filter(|x| !t.catalog.types.contains_key(&x.2.ty)).count(), by.values().map(Vec::len).sum::<usize>());
        let v = &t.coverage()["types"];
        assert_eq!(v["inferred"].as_u64().unwrap() + v["missing"].as_u64().unwrap(), by.values().map(Vec::len).sum::<usize>() as u64);
        assert_eq!(by, &all[0], "{}", t.catalog.target());
    }
}

/// Answers about every operator of every catalog: taken twice, noted twice and in another order they give the same catalog.
#[test]
fn learning_again_changes_nothing_on_any_catalog() {
    for t in targets() {
        let mut a = Answers::new(&t.catalog, false);
        t.catalog.classes.keys().for_each(|n| a.note(rules(), &t.catalog, n, agrees(t, n)));
        let mut again = Answers::new(&t.catalog, false);
        a.classes.iter().rev().for_each(|(n, k)| again.note(rules(), &t.catalog, n, k.clone()));
        assert!(again.to_json() == a.to_json(), "{}", t.catalog.target());
        let (once, twice) = (ok(a.resolve(t.catalog.clone())), ok(again.resolve(t.catalog.clone())));
        assert!(once.fingerprint() == twice.fingerprint() && once == twice, "{}", t.catalog.target());
    }
}

/// TouchDesigner has it and makes no new one: the program is warned, a plan that needs a new one stops, and one that is there may stay.
#[test]
fn an_operator_that_nobody_can_make_is_named_before_a_deployment() {
    let (plain, _) = asked("mathCHOP", |_| {});
    let (t, _) = asked("mathCHOP", |v| v["refused"] = json!(true));
    assert_eq!([&t, &plain, declared(None)].map(|t| t.creates("mathCHOP")), [Some(false), Some(true), None]);
    let body = "(let [k (td/constantCHOP :id \"k\") m (td/mathCHOP :id \"m\" :inputs [k])] (outputs :m m))";
    let codes = |t: &Target| diagnostics(t, body).iter().filter(|d| d.starts_with("W327")).count();
    assert_eq!((codes(&t), codes(&plain), codes(declared(None))), (1, 0, 0));
    // It decides something about a program, so a lock and a comparison see it.
    let d = tdl::schema::Differences::between(&plain.catalog, &t.catalog);
    assert!(d.catalog_changed && d.compatibility_review_required && t.fingerprint() != plain.fingerprint());
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let plan = |t: &Target, there: bool| {
        let text = format!("(module t)\n(defpatch main []\n {body})");
        let (sources, budget) = (&libs, Default::default());
        let job = tdl::compiler::Job { file: "t.tdl", text: &text, sources, patch: "main", target: t, budget, strict: false };
        let policy = tdl::lower::Policy { level: tdl::lower::Level::Native, rules: vec![], assets: &assets };
        let g = ok(job.native(&policy, ROOT)).graph;
        let live = if there { ok(tdl::tdxn::snapshot_of(&g)) } else { tdl::snapshot::Snapshot::empty(ROOT, "p1", "s1", &t.catalog.build) };
        let none = BTreeSet::new();
        tdl::plan::build(&tdl::plan::Request { graph: &g, live: &live, target: t, deletes: &none, approvals: &none })
            .map(|p| p.operations.len())
    };
    let e = plan(&t, false).unwrap_err();
    assert!(e.code == "E702" && e.logical_path.as_deref() == Some("main/m") && e.fixes[0].message.contains("`external`"), "{e:?}");
    assert_eq!((ok(plan(&plain, false)), ok(plan(&t, true))), (2, 0));
    assert!(tdl::show::show(&t, &["mathCHOP".into()], false).0.contains("refuses to make a new one"));
    // The shipped catalog knows some, and nothing is said about those that nobody tried.
    let (t, answers) = real();
    let refused: Vec<&String> = t.catalog.classes.keys().filter(|n| t.creates(n) == Some(false)).collect();
    assert!(!refused.is_empty() && refused.iter().all(|n| answers.classes[*n].refused && t.refused(n).is_some()));
    assert!(
        t.catalog.classes.keys().filter(|n| !answers.classes.contains_key(*n)).all(|n| t.creates(n).is_none() && t.refused(n).is_none())
    );
}
