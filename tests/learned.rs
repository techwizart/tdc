//! What a running TouchDesigner told about built-in operators, and what becomes of it. The answers here are made up from the catalogs themselves;
//! `tests/bridge/test_learn.py` asks a stand-in for them.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tdl::custom::Learned;
use tdl::learned::Answers;
use tdl::learning::{Creation, Learning};
use tdl::registry::Registry;
use tdl::resolve::{Contents, Item, Proof, Resolution, State};
use tdl::schema::{Catalog, Cause, Class, Discrepancy, Evidence, GENERIC, LABEL, Outcome, ParKind, Param, Params, Property, Target};

fn registry() -> Registry {
    Registry::open(&root().join("schemas")).unwrap()
}

/// What may be asked and kept, as `tdl schema learn` has it.
fn rules() -> &'static Learning {
    static L: OnceLock<Learning> = OnceLock::new();
    L.get_or_init(|| registry().learning().unwrap())
}

/// Every target of the repository with the list of inputs, before a TouchDesigner told anything.
fn targets() -> &'static [Target] {
    static T: OnceLock<Vec<Target>> = OnceLock::new();
    T.get_or_init(|| {
        let r = registry();
        let load = |key: String| {
            let bare = Catalog::load_declared(&r.file(Some(&key))).unwrap();
            r.target(Some(&key), None).unwrap().with_catalog(bare)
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

/// The numbers of inputs that somebody counted in the very build of a target.
fn counted(t: &Target, name: &str) -> Option<[u32; 2]> {
    t.catalog.classes[name].inputs.as_ref().filter(|f| f.evidence.certain()).map(|f| f.value)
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
    let [least, most] = counted(t, name).unwrap_or([0, 9999]);
    let text = t.text(name).map(|x| if x.table { "table" } else { "text" });
    let hangs = t.stands_under(name, None) == tdl::resolve::Fit::Yes;
    serde_json::from_value(
        json!({"label": name, "family": k.family, "custom": false, "min_inputs": least, "max_inputs": most, "outputs": 1,
        "params": params, "groups": k.groups, "text": text, "hangs": hangs}),
    )
    .unwrap()
}

/// Writes a catalog and its sources as `schema learn --write` does.
fn put_files(told: &Answers, declared: &Catalog, at: &std::path::Path) -> Catalog {
    let resolved = ok(told.resolve(declared.clone()));
    ok(tdl::files::publish(&told.files(at, declared, &resolved), true));
    resolved
}

fn with(t: &Target, told: impl IntoIterator<Item = (String, Learned)>) -> Target {
    by(rules(), t, told)
}

fn by(rules: &Learning, t: &Target, told: impl IntoIterator<Item = (String, Learned)>) -> Target {
    let mut a = Answers::new(&t.catalog, false);
    told.into_iter().for_each(|(n, k)| a.note(rules, &t.catalog, &n, k));
    let c = ok(a.resolve(t.catalog.clone()));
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

/// Whether a list looks like one that TouchDesigner defines: more than a start value, and no names of fonts, channels or devices.
fn fixed(items: &[String]) -> bool {
    items.len() > 1 && items.iter().all(|v| !v.contains(' ') && !v.starts_with(char::is_uppercase))
}

fn says(k: &Class, p: &str) -> Vec<String> {
    k.params.get(p).unwrap().conflicts.iter().filter(|c| matches!(c.cause, Cause::Told(..))).map(|c| c.text.clone()).collect()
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

/// A project with schemas of its own, the file of its catalog, and the files of that catalog with one answer. No TouchDesigner listens there.
fn with_one_answer() -> (tempfile::TempDir, std::path::PathBuf, Vec<(std::path::PathBuf, Vec<u8>)>) {
    let t = declared(None);
    let mut a = Answers::new(&t.catalog, false);
    a.note(rules(), &t.catalog, "mathCHOP", agrees(t, "mathCHOP"));
    let resolved = ok(a.resolve(t.catalog.clone()));
    let d = tempfile::tempdir().unwrap();
    let schemas = d.path().join("schemas");
    copy_dir(&root().join("schemas"), &schemas);
    let file = Registry::open(&schemas).unwrap().file(None);
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/main.tdl"), "(module main)\n(defpatch main [] (outputs :t (td/textDAT :id \"t\")))\n").unwrap();
    let host = "[target.stage.host]\nprofile = \"touchdesigner\"\nurl = \"http://127.0.0.1:9/mcp\"\n";
    std::fs::write(d.path().join("tdl.toml"), format!("[project]\nid = \"p\"\n[target.stage]\nroot = \"/project1/p\"\n{host}")).unwrap();
    let files = a.files(&file, &t.catalog, &resolved);
    (d, file, files)
}

/// Runs a command there.
fn at(d: &tempfile::TempDir, exit: i32, args: &[&str]) -> Value {
    let (code, out) = run_tdl(d.path(), &[args, &["--schemas", d.path().join("schemas").to_str().unwrap()]].concat());
    assert_eq!(code, exit, "{args:?}: {out}");
    serde_json::from_str(&out).unwrap()
}

fn sources(d: &tempfile::TempDir) -> Value {
    at(d, 0, &["schema", "audit"])["learning"]["sources"].clone()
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
        assert_eq!(at(&d, 0, &new)["written"].to_string().matches("catalog/catalog-").count(), there.len() + 1);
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

/// What names a place on one computer or in one network, or a person: a path, a drive, an address, a computer as Windows names it.
fn private(text: &str) -> bool {
    let numbers = |w: &str| w.split('.').filter(|n| n.parse::<u8>().is_ok()).count() == 4 && w.split('.').count() == 4;
    let word = |w: &str| {
        let drive = w.as_bytes().get(1) == Some(&b':') && w.as_bytes()[0].is_ascii_alphabetic() && w.len() > 2;
        let path = w.len() > 1 && w.starts_with(['/', '~']);
        drive || path || numbers(w) || w.contains("DESKTOP-") || w.contains("LAPTOP-") || w.contains("//")
    };
    // Two letters for a tab or a new line name nothing.
    let sign = ["\\t", "\\n", "\\r"].contains(&text);
    !sign && (text.contains(['\\', '@']) || text.split_whitespace().any(word))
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

// ---- the committed answers of a real TouchDesigner

/// The target with these answers in use, and the answers themselves.
fn real() -> &'static (Target, Answers) {
    static T: OnceLock<(Target, Answers)> = OnceLock::new();
    T.get_or_init(|| {
        let file = registry().file(Some(REAL));
        (declared(Some(REAL)).clone().with_catalog(ok(Catalog::load(&file))), ok(Answers::beside(&file)).unwrap())
    })
}
const REAL: &str = "2025.33230-windows";

fn found(t: &Target, class: &str, name: &str) -> Vec<(Resolution, String)> {
    t.findings_of(class, name, &t.catalog.classes[class].params[name]).into_iter().map(|f| (f.resolution, f.conflict)).collect()
}

/// A class of the default target of which the help says this about one parameter, after an answer about it.
fn known(class: &str, name: &str, field: &str, value: Value, told: Value) -> (Target, Param) {
    let t = declared(None);
    let answer = {
        let mut v = json!(agrees(t, class));
        v["params"][name][field] = told;
        serde_json::from_value::<Learned>(v).unwrap()
    };
    let mut c = t.catalog.clone();
    let p = c.classes.get_mut(class).unwrap().params.get_mut(name).unwrap();
    let mut v = json!(p);
    v[field] = if field == "menu" {
        json!({"values": value, "closed": false, "evidence": "Hint", "source": "somebody"})
    } else {
        json!({"value": value, "evidence": "Hint", "source": "somebody"})
    };
    *p = serde_json::from_value(v).unwrap();
    let t = with(&t.clone().with_catalog(c), [(class.to_string(), answer)]);
    let p = t.catalog.classes[class].params[name].clone();
    (t, p)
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
fn a_menu_holds_what_touchdesigner_offers_and_the_help_only_adds_a_question() {
    let (t, answers) = real();
    let values = |c: &str, p: &str| t.catalog.classes[c].params[p].menu.as_ref().unwrap().values.clone();
    assert_eq!(values("geometryCOMP", "instancerottoorder"), ["rottoxform", "rotaterotto", "rottorotate"]);
    assert_eq!(values("renderTOP", "antialias"), ["aa1", "aa2", "aa4", "aa8", "aa16", "aa32"]);
    for (class, name, how, only) in [
        ("geometryCOMP", "instancerottoorder", Resolution::Confirmed, vec!["default", "prerot", "postrot"]),
        ("addTOP", "format", Resolution::Confirmed, vec!["srgba8fixed", "rgb16float", "rgb32float"]),
        ("renderTOP", "antialias", Resolution::Confirmed, vec!["aa8mid", "aa8high", "aa16low", "aa16mid", "aa16high"]),
    ] {
        let rows = found(t, class, name);
        assert!(rows.len() == 1 && rows[0].0 == how && only.iter().all(|v| rows[0].1.contains(&format!("{v:?}"))), "{rows:?}");
        let help = &declared(Some(REAL)).catalog.classes[class].params[name].menu.as_ref().unwrap().values;
        assert!(only.iter().all(|v| help.iter().any(|h| h == v) && !values(class, name).iter().any(|x| x == v)), "{class}.{name}");
    }
    // The same for every menu: an offered word is right, one that only the help has is a warning, and no list is complete that lacks one.
    let mut only = 0;
    for (n, k) in &answers.classes {
        for (name, x) in &k.params {
            let Some(p) = BTreeMap::get(&t.catalog.classes[n].params, name).filter(|p| t.catalog.kind(p) == ParKind::Menu) else {
                continue;
            };
            let Some(offered) = &x.menu else { continue };
            assert_eq!(&p.menu.as_ref().unwrap().values, offered, "{n}.{name}");
            assert!(offered.iter().all(|v| t.catalog.item(p, v) == Item::Listed), "{n}.{name}");
            let help = BTreeMap::get(&declared(Some(REAL)).catalog.classes[n].params, name).and_then(|p| p.menu.as_ref());
            for v in help.filter(|m| !m.is_borrowed()).iter().flat_map(|m| &m.values).filter(|v| !offered.contains(v)) {
                only += 1;
                assert!(matches!(t.catalog.item(p, v), Item::Unlisted(_)), "{n}.{name} {v}");
                assert!(
                    p.conflicts.iter().any(|c| matches!(c.cause, Cause::Told(Property::Menu, _)) && c.text.contains(&format!("{v:?}"))),
                    "{n}.{name} {v}"
                );
            }
        }
    }
    assert!(only > 0, "nothing was compared");
    // Inspection and the compiler say the same.
    let (code, out) = run_tdl(
        &root(),
        &["schema", "inspect", "renderTOP", "antialias", "--catalog", REAL, "--schemas", root().join("schemas").to_str().unwrap()],
    );
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, &v["declared"]["menu"]["values"]), (0, &json!(["aa1", "aa2", "aa4", "aa8", "aa16", "aa32"])));
    assert_eq!(v["findings"][0]["resolution"], "confirmed");
    let said = |word: &str| {
        let d =
            diagnostics(t, &format!("(outputs :r (td/renderTOP :id \"r\" :camera (ref (td/cameraCOMP :id \"c\")) :antialias \"{word}\"))"));
        d.into_iter().filter(|d| d.contains("antialias")).collect::<Vec<_>>()
    };
    assert_eq!(said("aa8"), Vec::<String>::new());
    assert!(said("aa8high")[0].starts_with("W311"), "{:?}", said("aa8high"));
}

#[test]
fn suggestions_of_a_text_stay_and_are_as_sure_as_the_weakest() {
    let (t, _) = real();
    // What a pattern may name depends on the operator before it, so what the help lists is still worth a proposal.
    for (class, name) in [("deletePOP", "pattern0pattern"), ("randomPOP", "map0parm")] {
        let (p, help) = (&t.catalog.classes[class].params[name], &declared(Some(REAL)).catalog.classes[class].params[name]);
        let (m, h) = (p.menu.as_ref().unwrap(), help.menu.as_ref().unwrap());
        assert!(h.values.iter().all(|v| m.values.contains(v)) && !m.closed, "{class}.{name}");
        assert_eq!((m.evidence, &m.source), (Evidence::Hint, &h.source), "{class}.{name}");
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
fn the_audit_tells_settled_from_open_and_open_from_contradicted() {
    let (t, _) = real();
    let v = t.conflicts(false);
    let n = |k: &str| v["resolutions"][k].as_u64().unwrap();
    // Nothing is left out: every text that the catalog recorded has a row.
    let all = t.findings();
    for (class, k) in &t.catalog.classes {
        for (p, x) in k.params.iter().filter(|x| !x.1.conflicts.is_empty()) {
            let rows = all.iter().filter(|f| f.class == *class && f.param == *p).map(|f| &f.conflict).collect::<Vec<_>>();
            assert!(x.conflicts.iter().all(|c| rows.contains(&&c.text)), "{class}.{p}");
        }
    }
    assert_eq!(v["discrepancies"].as_u64().unwrap(), n("normalized") + n("confirmed") + n("inferred") + n("incomplete") + n("unresolved"));
    // A running TouchDesigner contradicts no declaration of this build. What is left are lists that the help itself mixes up.
    assert!(all.iter().filter(|f| f.resolution == Resolution::Unresolved).all(|f| f.cause == Some(Cause::Items)));
    let a = t.audit(false);
    let menus = &t.coverage()["menus"];
    let count = |k: &str| menus[k].as_u64().unwrap();
    let kinds = t.catalog.classes.values().flat_map(|k| k.params.values()).filter(|p| t.catalog.kind(p) == ParKind::Menu).count() as u64;
    assert_eq!(count("closed") + count("open") + count("incomplete") + count("conflicting") + count("unknown"), kinds);
    assert_eq!(a["features"]["parameters: menu"]["partly"].as_u64().unwrap(), count("unknown") + count("incomplete"));
    assert_eq!(a["discrepancies"]["added"].as_array().unwrap().len() as u64, n("added"));
    for how in ["unresolved", "incomplete"] {
        let rows = a["discrepancies"][how].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["parameters"].as_u64().unwrap()).sum::<u64>(), n(how), "{how}");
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

/// Whether an operator may be made to ask it says nothing about its menus.
#[test]
fn the_same_evidence_judges_a_menu_the_same_on_every_class() {
    let (t, answers) = real();
    let (bare, how) = (&declared(Some(REAL)).catalog, rules().creations(t));
    // Of these three only the first is made unasked.
    assert_eq!(how["addTOP"], Creation::Harmless);
    assert!(matches!((&how["depthTOP"], &how["renderTOP"]), (Creation::Unknown(_), Creation::Unknown(_))));
    let says = |class: &str, name: &str| {
        let p = &t.catalog.classes[class].params[name];
        let m = p.menu.as_ref().unwrap();
        // The text of a difference names the page of the help, which each class has for itself.
        let verdicts: Vec<_> = found(t, class, name).into_iter().map(|f| f.0).collect();
        (m.closed, m.evidence, m.values.clone(), verdicts)
    };
    // Both list the same; TouchDesigner has an item that the help lacks; the help has items that TouchDesigner lacks.
    for (name, closed) in [("fillmode", true), ("filtertype", false), ("format", false)] {
        let all = ["addTOP", "depthTOP", "renderTOP"].map(|c| says(c, name));
        assert!(all[0].0 == closed && all[0] == all[1] && all[0] == all[2], "{name}: {all:?}");
    }
    assert!(says("renderTOP", "rendermode").0 && says("renderTOP", "cullface").0 && says("depthTOP", "pixelformat").0);
    assert!(!says("renderTOP", "antialias").0);
    // The compiler: a list that is complete refuses, one that lacks documented items warns.
    let body = |class: &str, field: &str| match class {
        "addTOP" => format!("(let [a (td/constantTOP :id \"a\")] (outputs :r (td/addTOP :id \"r\" :inputs [a a] {field})))"),
        "depthTOP" => format!("(outputs :r (td/depthTOP :id \"r\" {field}))"),
        _ => format!("(outputs :r (td/renderTOP :id \"r\" :camera (ref (td/cameraCOMP :id \"c\")) {field}))"),
    };
    for class in ["addTOP", "depthTOP", "renderTOP"] {
        let said = |field: &str| {
            diagnostics(t, &body(class, field)).into_iter().filter(|d| d.contains(class) && d.contains("item")).collect::<Vec<_>>()
        };
        for (field, code) in [
            (":fillmode \"best\"", ""),
            (":fillmode \"nonsense\"", "E313"),
            (":format \"rgba16float\"", ""),
            (":format \"srgba8fixed\"", "W311"),
            (":format \"nonsense\"", "W311"),
        ] {
            let d = said(field);
            assert_eq!(
                d.iter().map(|d| &d[..4]).collect::<Vec<_>>(),
                if code.is_empty() { vec![] } else { vec![code] },
                "{class} {field}: {d:?}"
            );
        }
        let (code, out) = run_tdl(
            &root(),
            &["schema", "inspect", class, "fillmode", "--catalog", REAL, "--schemas", root().join("schemas").to_str().unwrap()],
        );
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((code, &v["declared"]["menu"]["closed"]), (0, &json!(true)), "{class}");
    }
    // The same over the whole catalog: what the help and TouchDesigner list decides, and in many groups both kinds of operators stand.
    type Seen = (bool, Evidence, Vec<String>, Vec<Resolution>);
    let mut by: BTreeMap<String, (Seen, String, BTreeSet<bool>)> = BTreeMap::new();
    for (n, k) in &answers.classes {
        for (p, x) in &k.params {
            let Some(d) = BTreeMap::get(&bare.classes[n].params, p).filter(|d| bare.kind(d) == ParKind::Menu) else { continue };
            let Some(m) = t.catalog.classes[n].params[p].menu.as_ref().filter(|_| x.menu.is_some()) else { continue };
            let about = |f: &tdl::resolve::Finding| matches!(f.cause, Some(Cause::Told(Property::Menu, _)));
            let told = t.findings_of(n, p, &t.catalog.classes[n].params[p]).iter().filter(|f| about(f)).map(|f| f.resolution).collect();
            let seen = (m.closed, m.evidence, m.values.clone(), told);
            let help = d.menu.as_ref().map(|m| (m.is_borrowed(), m.values.iter().collect::<BTreeSet<_>>()));
            let evidence = format!("{help:?} {:?} {}", x.menu, x.grows);
            let row = by.entry(evidence).or_insert_with(|| (seen.clone(), format!("{n}.{p}"), BTreeSet::new()));
            assert_eq!(row.0, seen, "{n}.{p} and {}", row.1);
            row.2.insert(how[n.as_str()] == Creation::Harmless);
        }
    }
    assert!(by.values().filter(|r| r.2.len() == 2).count() > 20);
}

#[test]
fn a_menu_that_may_grow_stays_open_on_every_class() {
    let t = declared(None);
    // The help describes a new operator as well, so that both agree proves nothing here: the items follow a mode, a camera, a file.
    for (class, name) in [
        ("textCOMP", "formatting"),
        ("orbbecTOP", "depthres"),
        ("gltfinCOMP", "scene"),
        ("pointfileinTOP", "red"),
        ("textCOMP", "typeface"),
    ] {
        let (t, k) = asked(class, |_| {});
        let p = &k.params[name];
        let m = p.menu.as_ref().unwrap();
        assert_eq!((m.closed, m.evidence, p.conflicts.len()), (false, Evidence::Observed, 0), "{class}.{name}");
        assert!(matches!(t.catalog.item(p, "another"), Item::Unlisted(_)), "{class}.{name}");
        // Its neighbours are judged by themselves.
        assert!(k.params.values().any(|p| p.menu.as_ref().is_some_and(|m| m.closed)), "{class}");
    }
    assert!(rules().grows("textCOMP", "formatting") && !rules().grows("textCOMP", "type"));
    // The same on an operator that is made without a question.
    assert_eq!(rules().creations(t)["mathCHOP"], Creation::Harmless);
    let judged = |help: Value, offered: Value| {
        let (t, p) = known("mathCHOP", "chopop", "menu", help, offered);
        (p.menu.unwrap().closed, found(&t, "mathCHOP", "chopop").into_iter().map(|f| f.0).collect::<Vec<_>>())
    };
    assert_eq!(judged(json!(["a", "b"]), json!(["b", "a"])), (true, vec![]));
    assert_eq!(judged(json!(["default"]), json!(["default"])), (false, vec![]));
    assert_eq!(judged(json!(["Arial", "Bold Italic"]), json!(["Arial", "Bold Italic"])), (false, vec![]));
    // Items that only the help names: settled where the list is a fixed one, a question where it may grow.
    assert_eq!(judged(json!(["a", "b", "c"]), json!(["a", "b"])), (false, vec![Resolution::Confirmed]));
    assert_eq!(judged(json!(["default", "c"]), json!(["default"])), (false, vec![Resolution::Incomplete]));
    // One that TouchDesigner itself calls dynamic gives no list at all, and the help keeps its hint.
    let (_, k) = asked("mathCHOP", |v| v["params"]["chopop"]["varies"] = json!(["menu"]));
    let p = &k.params["chopop"];
    assert_eq!(
        (p.menu.as_ref().map(|m| (m.closed, m.evidence)), p.dynamic.clone()),
        (Some((false, Evidence::Hint)), vec!["menu".to_string()])
    );
}

#[test]
fn answers_of_an_older_form_are_refused_with_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("td-x.learned.json");
    std::fs::write(&file, real().1.to_json().replacen("tdl.learned/2", "tdl.learned/1", 1)).unwrap();
    let d = Answers::load(&file).unwrap_err();
    assert!(d.code == "E401" && d.message.contains("tdl.learned/1") && d.fixes[0].message.contains("tdl schema learn"), "{d:?}");
}

// ---- how well each property is known

/// Every parameter of a target with its class.
fn params(t: &Target) -> impl Iterator<Item = (&String, &String, &Param)> {
    t.catalog.classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)))
}

#[test]
fn what_a_difference_means_is_not_read_from_its_words() {
    // The files hold only words. The import wrote all of them, so all are recognized.
    for t in targets() {
        assert!(
            params(t).flat_map(|x| &x.2.conflicts).all(|c| !matches!(c.cause, Cause::Other | Cause::Told(..))),
            "{}",
            t.catalog.target()
        );
    }
    for t in [declared(None), &real().0] {
        let mut c = t.catalog.clone();
        for k in c.classes.values_mut() {
            let names: Vec<String> = k.params.keys().cloned().collect();
            for p in names {
                k.params.get_mut(&p).unwrap().conflicts.iter_mut().for_each(|d| d.text = "said in another way".into());
            }
        }
        let other = t.clone().with_catalog(c);
        let how = |t: &Target| t.findings().into_iter().map(|f| (f.class, f.param, f.resolution, f.cause, f.why)).collect::<Vec<_>>();
        assert_eq!(how(&other), how(t));
        assert_eq!(other.coverage(), t.coverage());
    }
    // The other way round: words that only look like those of an answer decide nothing.
    let mut p = known("mathCHOP", "gain", "default", json!(2.0), json!(3.0)).1;
    assert!(p.conflicts.iter().any(|c| c.cause == Cause::Told(Property::Default, Outcome::Settled)));
    p.conflicts = vec![Discrepancy::from("a running TouchDesigner has the default 3.0, declared is 2.0".to_string())];
    assert_eq!(declared(None).state("mathCHOP", "gain", &p, Property::Default), State::Known);
}

#[test]
fn every_property_has_the_state_that_its_evidence_gives() {
    let (t, _) = real();
    let of = |class: &str, name: &str, what| t.state(class, name, &t.catalog.classes[class].params[name], what);
    for (class, name, what, state) in [
        ("mathCHOP", "gain", Property::Default, State::Known),
        ("mathCHOP", "gain", Property::Range, State::Known),
        ("mathCHOP", "gain", Property::Menu, State::NotApplicable),
        ("renderTOP", "fillmode", Property::Menu, State::Known),
        // An expression decides, and the menu of a pattern shows what is there. The pattern itself is a fact.
        ("analyzeCHOP", "autoexportroot", Property::Default, State::Dynamic),
        ("analyzeCHOP", "scope", Property::Default, State::Known),
        // TouchDesigner was asked and gave none.
        ("pointfileselectTOP", "red", Property::Default, State::Missing),
        // An event has nothing to go back to.
        ("countCHOP", "countup", Property::Default, State::NotApplicable),
        ("accumulatePOP", "freeextragpumem", Property::Default, State::NotApplicable),
        // Nobody asked, and the help gives one name for two items.
        ("webrenderTOP", "audio", Property::Menu, State::Conflicting),
    ] {
        assert_eq!(of(class, name, what), state, "{class}.{name} {what:?}");
    }
    let after = |field: &str, name: &str, old: Value, told: Value, what| {
        let (t, p) = known("mathCHOP", name, field, old, told);
        t.state("mathCHOP", name, &p, what)
    };
    assert_eq!(after("default", "gain", json!(2.0), json!(3.0), Property::Default), State::Known);
    assert_eq!(after("range", "gain", json!([0.0, 1.0]), json!([0.0, null]), Property::Range), State::Known);
    assert_eq!(after("menu", "chopop", json!(["off", "x"]), json!(["off", "add"]), Property::Menu), State::Known);
    // One item is only where such a list starts.
    assert_eq!(after("menu", "chopop", json!(["off", "x"]), json!(["off"]), Property::Menu), State::Incomplete);
    let (t, k) = asked("mathCHOP", |v| {
        v["params"].as_object_mut().unwrap().remove("gain");
        v["params"]["postoff"]["varies"] = json!(["default"]);
    });
    assert_eq!(t.state("mathCHOP", "gain", &k.params["gain"], Property::Type), State::Conflicting);
    assert_eq!(t.state("mathCHOP", "postoff", &k.params["postoff"], Property::Default), State::Dynamic);
}

#[test]
fn coverage_counts_everything_once_and_apart_for_operators_that_were_asked() {
    let (real, answers) = real();
    for t in targets().iter().chain([real]) {
        let v = t.coverage();
        let n = |v: &Value| v.as_u64().unwrap();
        let groups = [&v["facts"]["observed"], &v["facts"]["not_observed"]];
        for (what, total) in [
            ("types", "parameters"),
            ("menus", "parameters"),
            ("defaults", "parameters"),
            ("ranges", "parameters"),
            ("inputs", "operators"),
            ("outputs", "operators"),
        ] {
            for g in groups {
                assert_eq!(g[what].as_object().unwrap().values().map(n).sum::<u64>(), n(&g[total]), "{what}");
            }
            if ["types", "defaults", "ranges"].contains(&what) {
                for (state, all) in v[what].as_object().unwrap() {
                    assert_eq!(n(all), groups.iter().map(|g| n(&g[what][state])).sum::<u64>(), "{what} {state}");
                }
            }
        }
        assert_eq!(groups.iter().map(|g| n(&g["operators"])).sum::<u64>(), t.catalog.classes.len() as u64);
        assert_eq!(groups.iter().map(|g| n(&g["parameters"])).sum::<u64>(), n(&v["parameters"]));
        // A default is asked of everything but a pulse, and what is still to be asked is what is missing.
        let pulses = params(t).filter(|x| t.catalog.kind(x.2) == ParKind::Pulse).count() as u64;
        assert!(pulses > 0 && n(&v["defaults"]["not_applicable"]) == pulses);
        let open: usize = t.learnable().values().filter_map(|k| k.get("defaults")).sum();
        assert_eq!(open as u64, n(&groups[1]["defaults"]["missing"]));
        // An operator that nobody asked has nothing that varies.
        assert_eq!((n(&groups[1]["defaults"]["dynamic"]), n(&groups[1]["left_out"])), (0, 0));
        let row = &t.audit(false)["features"]["parameters: default"];
        assert_eq!(["supported", "partly", "conflicting"].iter().map(|k| n(&row[*k])).sum::<u64>(), n(&v["parameters"]) - pulses);
    }
    let v = real.coverage();
    let asked = &v["facts"]["observed"];
    assert_eq!(asked["operators"], json!(answers.classes.len()));
    // Of an operator that was asked, a default is missing only where the answer has none.
    for (n, p, _) in
        params(real).filter(|(n, p, x)| answers.classes.contains_key(*n) && real.state(n, p, x, Property::Default) == State::Missing)
    {
        assert!(answers.classes[n].params.get(p).is_none_or(|x| x.default.is_null()), "{n}.{p}");
    }
    let known = |n: &String, p: &String| {
        BTreeMap::contains_key(&real.catalog.classes[n].params, p) || real.catalog.classes[n].params.block(p).is_some()
    };
    let hidden = |n: &String, p: &String| real.catalog.classes[n].hidden.contains_key(p);
    let count = real.catalog.classes.values().map(|k| k.hidden.len()).sum::<usize>();
    assert!(count > 0 && asked["hidden"] == json!(count) && v["facts"]["not_observed"]["hidden"] == 0);
    let left = answers
        .classes
        .iter()
        .flat_map(|(n, k)| k.params.keys().map(move |p| (n, p)))
        .filter(|(n, p)| !known(n, p) && !hidden(n, p))
        .count();
    assert_eq!(asked["left_out"], json!(left));
}

#[test]
fn audit_inspection_and_compiler_agree_about_every_parameter() {
    let (t, _) = real();
    for t in [declared(None), t] {
        let open =
            |r: Resolution| t.findings().into_iter().filter(|f| f.resolution == r).map(|f| (f.class, f.param)).collect::<BTreeSet<_>>();
        let states: Vec<_> = params(t).map(|(n, p, x)| (n, p, x, t.states(n, p, x))).collect();
        // A property is in conflict where the report has an open conflict. A settled one is history. Items of a text are only suggestions.
        let menus = |(n, p): &(String, String)| t.catalog.kind(&t.catalog.classes[n].params[p]) != ParKind::OpenMenu;
        let wrong = states
            .iter()
            .filter(|x| x.3.values().any(|s| *s == State::Conflicting))
            .map(|x| (x.0.clone(), x.1.clone()))
            .collect::<BTreeSet<_>>();
        assert_eq!(wrong, open(Resolution::Unresolved).into_iter().filter(menus).collect::<BTreeSet<_>>());
        assert!(!wrong.is_empty() && !open(Resolution::Confirmed).is_empty());
        for (n, p, x, s) in &states {
            // Only a list that is known refuses a word.
            let refuses = matches!(t.catalog.item(x, "no such item"), Item::Refused(_));
            assert!(!refuses || s[&Property::Menu] == State::Known, "{n}.{p}");
            assert!(s[&Property::Default] != State::Known || x.default.is_some(), "{n}.{p}");
            assert!(s[&Property::Default] != State::Missing || x.default.is_none(), "{n}.{p}");
        }
        // The audit counts exactly these.
        let c = t.audit(false)["facts"].clone();
        for (what, of) in
            [("types", Property::Type), ("menus", Property::Menu), ("defaults", Property::Default), ("ranges", Property::Range)]
        {
            for state in State::ALL {
                let n = states.iter().filter(|x| x.3[&of] == state).count() as u64;
                let word = json!(state).as_str().unwrap().to_string();
                let of = |g: &str| c[g][what][&word].as_u64().unwrap();
                assert_eq!(of("observed") + of("not_observed"), n, "{what} {word}");
            }
        }
    }
    // The commands say the same.
    let schemas = root().join("schemas");
    let run = |args: &[&str]| {
        let (code, out) = run_tdl(&root(), &[args, &["--catalog", REAL, "--schemas", schemas.to_str().unwrap()]].concat());
        assert_eq!(code, 0, "{out}");
        out
    };
    let v: Value = serde_json::from_str(&run(&["schema", "audit"])).unwrap();
    assert_eq!(v["facts"], t.audit(false)["facts"]);
    let v: Value = serde_json::from_str(&run(&["schema", "inspect", "webrenderTOP", "audio"])).unwrap();
    assert_eq!(v["states"], json!(t.states("webrenderTOP", "audio", &t.catalog.classes["webrenderTOP"].params["audio"])));
    let said = |field: &str| {
        let d = diagnostics(t, &format!("(outputs :r (td/webrenderTOP :id \"r\" {field}))"));
        d.iter().map(|d| d[..4].to_string()).filter(|d| ["E313", "W311"].contains(&d.as_str())).collect::<Vec<_>>()
    };
    assert_eq!(said(":audio \"nonsense\""), ["W311"]);
}

// ---- parameters whose declaration names no type that anybody defines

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

// ---- from the answer of the bridge to the compiler

/// Real answers about menus: what is kept of them, how well the menu is known then, and which words a program may write.
#[test]
fn what_touchdesigner_says_about_a_menu_reaches_the_compiler_or_is_named_as_dynamic() {
    let t = declared(Some(REAL));
    let table: Value = serde_json::from_str(&read("tests/fixtures/bridge/menus.json")).unwrap();
    for c in table["cases"].as_array().unwrap() {
        let (class, name) = c["of"].as_str().unwrap().split_once('.').unwrap();
        let mut v = json!(agrees(t, class));
        // The bridge writes an empty list where there is none.
        let menu = if c["names"].is_null() && c["type"] == "ParMenu" { json!([]) } else { c["names"].clone() };
        v["params"][name] = json!({"type": c["type"], "label": "x", "page": "x", "style": "x", "menu": menu, "menu_labels": c["labels"], "default": c["default"]});
        let mut a = Answers::new(&t.catalog, false);
        a.note(rules(), &t.catalog, class, serde_json::from_value(v).unwrap());
        let once = a.classes[class].clone();
        a.note(rules(), &t.catalog, class, once.clone());
        assert_eq!(a.classes[class], once, "{c}: judged again it is another answer");
        let kept = json!(once.params[name]);
        for f in ["menu", "menu_labels", "numbers", "default", "varies", "filtered"] {
            assert_eq!(kept.get(f), c["keeps"].get(f), "{c}: {f}");
        }
        let t = t.clone().with_catalog(ok(a.resolve(t.catalog.clone())));
        let p = &t.catalog.classes[class].params[name];
        if let Some(state) = c.get("state") {
            assert_eq!(&json!(t.state(class, name, p, Property::Menu)), state, "{c}");
        }
        for (word, want) in c.get("words").and_then(Value::as_object).into_iter().flatten() {
            let is = match t.catalog.item(p, word) {
                Item::Listed => "listed",
                Item::Refused(_) => "refused",
                Item::Unlisted(_) => "unlisted",
                Item::NoList => "unknown",
                Item::Free => "free",
            };
            assert_eq!(is, want, "{class}.{name} {word:?}");
        }
    }
}

#[test]
fn every_menu_of_an_operator_that_was_asked_is_known_or_dynamic() {
    let (t, answers) = real();
    let v = &t.coverage()["facts"]["observed"]["menus"];
    assert_eq!((&v["missing"], &v["inferred"], &v["conflicting"]), (&json!(0), &json!(0), &json!(0)), "{v}");
    let mut numbered = 0;
    for (n, k) in &answers.classes {
        for (p, x) in &t.catalog.classes[n].params {
            let Some(m) = x.menu.as_ref().filter(|m| m.numbers.is_some()) else { continue };
            numbered += 1;
            // The default is one of the numbers, and no list was thrown away for it.
            let d = x.default.as_ref().unwrap().value.as_str().unwrap();
            assert!(matches!(t.catalog.item(x, d), Item::Listed) && k.params[p].menu.is_none(), "{n}.{p}");
            assert_eq!(m.evidence, Evidence::Observed, "{n}.{p}");
        }
    }
    let reviewed = answers.classes.values().flat_map(|k| k.params.values()).filter(|x| x.numbers.is_some() && !x.hidden).count();
    assert!(numbered > 0 && numbered == reviewed, "{numbered} of {reviewed}");
    let said = |class: &str, field: &str| {
        let (first, inputs) = match class {
            "addTOP" => ("a (td/constantTOP :id \"a\")", "[a a]"),
            _ => ("a (td/gridSOP :id \"a\")", if class == "filletSOP" { "[a]" } else { "[a a]" }),
        };
        let d = diagnostics(t, &format!("(let [{first}] (outputs :r (td/{class} :id \"r\" :inputs {inputs} {field})))"));
        d.into_iter().filter(|d| d.contains(class)).collect::<Vec<_>>()
    };
    // All of these words became something else in TouchDesigner without a word.
    assert_eq!(said("addTOP", ":chanmask \"7\""), Vec::<String>::new());
    assert!(said("addTOP", ":chanmask \"rgb\"")[0].starts_with("E313"));
    // TouchDesigner keeps a higher number. That is no proof that it means something.
    assert!(said("addTOP", ":chanmask \"16\"")[0].starts_with("W311") && said("filletSOP", ":primtype \"4\"")[0].starts_with("W311"));
    assert_eq!(said("filletSOP", ":primtype \"2\""), Vec::<String>::new());
    assert!(said("filletSOP", ":primtype \"nurbs\"")[0].starts_with("E313"));
    assert_eq!(said("booleanSOP", ":booleanop \"aedge\\t\""), Vec::<String>::new());
    assert!(said("booleanSOP", ":booleanop \"aedge\"")[0].starts_with("W311"));
    // What people read says it as well.
    let show = tdl::show::show(t, &["addTOP".into(), "booleanSOP".into()], true).0;
    assert!(show.contains("a number from 0 to 15 as text") && show.contains("\"aedge\\t\""), "{show}");
}

#[test]
fn a_menu_has_numbers_only_where_a_review_and_the_answer_agree() {
    let t = declared(Some(REAL));
    // What becomes of a menu without names, with this default, this mark of the bridge and these rules.
    let judged = |rules: &Learning, t: &Target, class: &str, name: &str, default: &str, varies: &[&str]| {
        let mut v = json!(agrees(t, class));
        v["params"][name] =
            json!({"type": "ParMenu", "label": "x", "page": "x", "style": "x", "menu": [], "default": default, "varies": varies});
        let t = by(rules, t, [(class.to_string(), serde_json::from_value::<Learned>(v).unwrap())]);
        let p = t.catalog.classes[class].params[name].clone();
        (
            p.menu.as_ref().and_then(|m| m.numbers),
            t.state(class, name, &p, Property::Menu),
            matches!(t.catalog.item(&p, "word"), Item::Refused(_)),
        )
    };
    let after = |t: &Target, class: &str, name: &str, default: &str, varies: &[&str]| judged(rules(), t, class, name, default, varies);
    assert_eq!(after(t, "addTOP", "chanmask", "15", &[]), (Some(15), State::Known, true));
    // Nobody looked at the same menu in another build or on another platform.
    for other in targets().iter().filter(|o| o.catalog.target() != t.catalog.target()) {
        assert_eq!(after(other, "addTOP", "chanmask", "15", &[]), (None, State::Missing, false), "{}", other.catalog.target());
    }
    // The default is higher than the review allows, or no number at all: then the review is about something else.
    assert_eq!(after(t, "addTOP", "chanmask", "40", &[]).0, None);
    assert_eq!(after(t, "addTOP", "chanmask", "red", &[]).0, None);
    // Two operators do not agree about it.
    assert_eq!(after(t, "addTOP", "chanmask", "15", &["menu"]), (None, State::Dynamic, false));
    // A rule says that the menu grows, which counts more, also against one that says how many numbers it has.
    assert_eq!(after(t, "gltfinCOMP", "scene", "0", &[]), (None, State::Dynamic, false));
    let mut c: Value = serde_json::from_str(&read("schemas/learning.json")).unwrap();
    c["grows"].as_array_mut().unwrap().push(json!({"params": ["addTOP.chanmask"], "source": "a test"}));
    let grows = ok(Learning::parse(&c.to_string()));
    assert_eq!(judged(&grows, t, "addTOP", "chanmask", "15", &[]), (None, State::Dynamic, false));
    // Without the review nothing is concluded from the same answer.
    c["grows"].as_array_mut().unwrap().pop();
    c["numbered"] = json!([]);
    let bare = ok(Learning::parse(&c.to_string()));
    assert_eq!(judged(&bare, t, "addTOP", "chanmask", "15", &[]), (None, State::Missing, false));
    // The words of the help stay a hint then, where a review would have thrown them out.
    assert_eq!(judged(&bare, t, "filletSOP", "primtype", "0", &[]), (None, State::Inferred, false));
}

#[test]
fn a_fact_that_was_left_out_is_told_apart_from_one_that_differs() {
    let (t, answers) = real();
    let marks = |of: fn(&tdl::custom::Told) -> &Vec<String>, what: &str| -> BTreeSet<(String, String)> {
        let all = answers.classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)));
        all.filter(|x| of(x.2).iter().any(|f| f == what)).map(|(n, p, _)| (n.clone(), p.clone())).collect()
    };
    for (what, property) in [("menu", Property::Menu), ("default", Property::Default)] {
        let (varies, filtered) = (marks(|x| &x.varies, what), marks(|x| &x.filtered, what));
        assert!(varies.is_disjoint(&filtered) && !filtered.is_empty());
        // The state says which of both it was, for every parameter that the property applies to.
        for (n, p, x) in params(t) {
            let (at, state) = ((n.clone(), p.clone()), t.state(n, p, x, property));
            assert!(state != State::Filtered || filtered.contains(&at), "{n}.{p} {what}");
            assert!(!filtered.contains(&at) || matches!(state, State::Filtered | State::NotApplicable), "{n}.{p} {what}: {state:?}");
            assert!(!varies.contains(&at) || matches!(state, State::Dynamic | State::NotApplicable), "{n}.{p} {what}: {state:?}");
        }
    }
    // A value that differs and may be private is only said to differ.
    let (_, k) = asked("constantCHOP", |v| {
        v["params"]["const0name"]["default"] = json!("studio_pc");
        v["params"]["const0name"]["varies"] = json!(["default"]);
    });
    let p = &k.params["const0name"];
    assert_eq!((&p.dynamic[..], &p.filtered[..], p.default.is_some()), (&["default".to_string()][..], &[][..], false));
}

/// A text that somebody accepted for one parameter is no secret there, and nowhere else.
#[test]
fn a_reviewed_text_counts_only_for_its_parameter() {
    let t = declared(None);
    let kept = |rules: &Learning, class: &str, name: &str, default: &str| {
        let mut v = json!(agrees(t, class));
        v["params"][name] = json!({"type": "ParStr", "label": "x", "page": "x", "style": "x", "default": default});
        let mut a = Answers::new(&t.catalog, false);
        a.note(rules, &t.catalog, class, serde_json::from_value(v).unwrap());
        (a.classes[class].params[name].default == default, a.classes[class].params[name].filtered.clone())
    };
    let gone = (false, vec!["default".to_string()]);
    // The answers of 2025.33230 have it, which serves another build as well.
    assert_eq!(kept(rules(), "constantCHOP", "const0name", "chan1"), (true, vec![]));
    assert_eq!(kept(rules(), "textTOP", "text", "chan1"), gone);
    assert_eq!(kept(rules(), "constantCHOP", "const0name", "studio_pc"), gone);
    // Somebody writes it into the file of the answers. What a stand-in says there is no review.
    let mut a = Answers::new(&t.catalog, false);
    a.classes.insert("constantCHOP".into(), agrees(t, "constantCHOP"));
    a.classes.get_mut("constantCHOP").unwrap().params.get_mut("const0name").unwrap().default = json!("studio_pc");
    for modeled in [true, false] {
        a.modeled = modeled;
        let mut own = rules().clone();
        own.review(&a);
        assert_eq!(kept(&own, "constantCHOP", "const0name", "studio_pc").0, !modeled);
        assert_eq!(kept(&own, "textTOP", "text", "studio_pc"), gone);
    }
}

/// The known items of a menu stay without the private ones, and nothing that was left out makes the list look complete.
#[test]
fn a_menu_with_a_private_item_keeps_the_others_and_stays_open() {
    let t = declared(None);
    let items = |k: &Class| k.params["chopop"].menu.as_ref().map(|m| (m.values.clone(), m.closed, m.evidence, m.labels.clone())).unwrap();
    let (whole, _) = asked("mathCHOP", |_| {});
    let (known, closed, ..) = items(&whole.catalog.classes["mathCHOP"]);
    assert!(closed && known == t.catalog.classes["mathCHOP"].params["chopop"].menu.as_ref().unwrap().values);
    let (now, k) = asked("mathCHOP", |v| {
        let menu = v["params"]["chopop"]["menu"].as_array_mut().unwrap();
        // A word that only another menu has may be the name of something here.
        menu.splice(1..1, [json!("studio_pc"), json!("general")]);
        let labels: Vec<Value> = (0..menu.len())
            .map(|i| json!(if i == 1 { "PC of A. Person".into() } else { menu[i].as_str().unwrap().to_uppercase() }))
            .collect();
        v["params"]["chopop"]["menu_labels"] = json!(labels);
    });
    let (values, closed, evidence, labels) = items(&k);
    assert_eq!((&values, closed, evidence), (&known, false, Evidence::Observed));
    // Each label is still that of its own item.
    assert!(!labels.is_empty() && labels.iter().all(|(n, l)| *l == n.to_uppercase()), "{labels:?}");
    let p = &k.params["chopop"];
    assert_eq!((&p.filtered[..], &p.dynamic[..]), (&["menu".to_string()][..], &[][..]));
    assert_eq!(now.state("mathCHOP", "chopop", p, Property::Menu), State::Filtered);
    assert!(matches!((now.catalog.item(p, &known[0]), now.catalog.item(p, "studio_pc")), (Item::Listed, Item::Unlisted(_))));
    assert!(!json!(now.catalog).to_string().contains("studio_pc") && !json!(now.catalog).to_string().contains("A. Person"));
    // Items that only the help has are a question then and not settled.
    let (now, _) = asked("mathCHOP", |v| {
        let menu = v["params"]["chopop"]["menu"].as_array_mut().unwrap();
        *menu.last_mut().unwrap() = json!("studio_pc");
    });
    assert_eq!(found(&now, "mathCHOP", "chopop").into_iter().map(|f| f.0).collect::<Vec<_>>(), [Resolution::Incomplete]);
    // The items of a text only say what there is, so none of them stays, and the help keeps its suggestions.
    let (_, k) = asked("mathmixPOP", |v| v["params"]["comb0result"]["menu"].as_array_mut().unwrap().push(json!("studio_pc")));
    let p = &k.params["comb0result"];
    assert_eq!((p.menu.as_ref().unwrap().evidence, &p.filtered[..]), (Evidence::Hint, &["menu".to_string()][..]));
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

// ---- nothing gets lost without a word

/// An answer that differs from the declarations in every way that there is, spread over the parameters of a class.
fn varied(t: &Target, name: &str) -> Learned {
    let mut v = json!(agrees(t, name));
    let names: Vec<String> = v["params"].as_object().unwrap().keys().cloned().collect();
    for (i, n) in names.iter().enumerate() {
        let kind = t.catalog.kind(&t.catalog.classes[name].params[n]);
        let p = &mut v["params"][n];
        let number = matches!(kind, ParKind::Float | ParKind::Int);
        match i % 10 {
            0 if number => p["default"] = json!(3),
            0 if kind == ParKind::Str => p["default"] = json!("C:/Users/ann/take.wav"),
            1 if number => p["range"] = json!([0, null]),
            2 => p["varies"] = json!(["default"]),
            3 => p["varies"] = json!(["type"]),
            4 => p["hidden"] = json!(true),
            5 => p["read_only"] = json!(true),
            6 if kind == ParKind::Menu => {
                p["menu"] = json!(["off", "add", "webcam of ann"]);
                p["menu_labels"] = json!(["Off", "Add", "Webcam of Ann"]);
                p["default"] = Value::Null;
            }
            7 => p["type"] = json!(if number { "ParStr" } else { "ParFloat" }),
            8 => p["label"] = json!("Something Else"),
            9 => drop(v["params"].as_object_mut().unwrap().remove(n)),
            _ => {}
        }
    }
    for (n, hidden, ty) in [("zzshown", false, "ParInt"), ("zzhidden", true, "ParInt"), ("zzodd", false, "ParNobodyKnows")] {
        v["params"][n] = json!({"type": ty, "label": n, "page": "New", "style": "Int", "default": 2, "range": [0, 9], "hidden": hidden});
    }
    serde_json::from_value(v).unwrap()
}

/// What a TouchDesigner says reaches the catalog, or the catalog has a reason: on every shipped catalog, for its own answers and for some that differ in every way.
#[test]
fn whatever_was_said_is_kept_or_explained() {
    for t in targets() {
        let bare = &t.catalog;
        if let Some(a) = ok(Answers::beside(&registry().file(Some(&bare.key())))) {
            assert_eq!(a.unexplained(bare, &registry().catalog(Some(&bare.key())).unwrap()), Vec::<String>::new());
        }
        let raw: BTreeMap<String, Learned> = bare.classes.keys().map(|n| (n.clone(), varied(t, n))).collect();
        let mut a = Answers::new(bare, false);
        raw.iter().for_each(|(n, k)| a.note(rules(), bare, n, k.clone()));
        // On the way into the file: what is gone is named there, and no text of a person is.
        assert!(!a.to_json().to_lowercase().contains("ann/") && !a.to_json().to_lowercase().contains("webcam of"), "{}", bare.key());
        for (n, k) in &raw {
            for (p, x) in &k.params {
                let y = &a.classes[n].params[p];
                let gone = |f: &str| y.varies.iter().chain(&y.filtered).any(|v| v == f || v == "parameter");
                let nothing = x.default.is_null() || x.default == "" && x.ty == "ParMenu";
                assert!(y.default == x.default || nothing || gone("default"), "{n}.{p}: {} became {}", x.default, y.default);
                assert!(y.range == x.range || gone("range"), "{n}.{p}");
                let menu = |k: &tdl::custom::Told| k.menu.clone().unwrap_or_default();
                assert!(menu(x).iter().all(|v| menu(y).contains(v)) || gone("menu"), "{n}.{p}: {:?} became {:?}", x.menu, y.menu);
                assert!((x.hidden, &x.ty) == (y.hidden, &y.ty) && (x.label == y.label || gone("label")), "{n}.{p}");
                // A fact is one of both and never both.
                assert!(y.filtered.iter().all(|f| !y.varies.contains(f)), "{n}.{p}");
            }
        }
        // From there into the catalog, twice the same.
        let made = ok(a.resolve(bare.clone()));
        assert_eq!(a.unexplained(bare, &made), Vec::<String>::new(), "{}", bare.key());
        assert!(made.to_json() == ok(a.resolve(bare.clone())).to_json());
        let t = t.clone().with_catalog(made);
        let mut seen = BTreeSet::new();
        for (n, k) in &t.catalog.classes {
            assert!(
                k.hidden.contains_key("zzhidden") && k.params.contains_key("zzshown") && k.observed.as_ref().unwrap().left_out == 1,
                "{n}"
            );
            for (p, x) in &k.params {
                // Each reason has a state of its own.
                let state = t.state(n, p, x, Property::Default);
                let told = a.classes[n].params.get(p);
                let of = |list: fn(&tdl::custom::Told) -> &Vec<String>| told.is_some_and(|k| list(k).iter().any(|f| f == "default"));
                let typed =
                    !x.conflicts.iter().any(|c| matches!(c.cause, Cause::Told(Property::Type, _))) && t.catalog.kind(x) != ParKind::Pulse;
                if typed && x.default.is_none() && of(|k| &k.varies) {
                    assert_eq!(state, State::Dynamic, "{n}.{p}");
                }
                if typed && x.default.is_none() && of(|k| &k.filtered) {
                    assert_eq!(state, State::Filtered, "{n}.{p}");
                }
                seen.insert(state);
            }
        }
        for state in [State::Known, State::Dynamic, State::Filtered, State::Missing, State::NotApplicable] {
            assert!(seen.contains(&state), "{state:?} was never tried");
        }
    }
}

/// The test above is worth something only if a loss is found. Each of these takes one thing out of the catalog that the real answers made.
#[test]
fn every_kind_of_loss_is_found() {
    let (t, a) = real();
    let bare = &declared(Some(REAL)).catalog;
    let one = |f: &dyn Fn(&String, &Param) -> bool| {
        let all = t.catalog.classes.iter().filter(|x| a.classes.contains_key(x.0));
        all.flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)))
            .find(|(n, p, x)| a.classes[*n].params.contains_key(*p) && f(p, x))
            .map(|x| (x.0.clone(), x.1.clone()))
            .unwrap()
    };
    type Edit = fn(&mut Param);
    let edits: Vec<(&str, (String, String), Edit)> = vec![
        ("the default", one(&|_, x| x.default.is_some()), |p| p.default = None),
        ("the default", one(&|_, x| x.default.as_ref().is_some_and(|d| d.value.is_f64())), |p| {
            p.default.as_mut().unwrap().value = json!(12345.5)
        }),
        ("the range", one(&|_, x| x.range.is_some()), |p| p.range = None),
        ("the menu item", one(&|_, x| x.menu.as_ref().is_some_and(|m| m.closed && m.numbers.is_none())), |p| {
            drop(p.menu.as_mut().unwrap().values.pop())
        }),
        ("the label of", one(&|_, x| x.menu.as_ref().is_some_and(|m| !m.labels.is_empty() && m.evidence == Evidence::Observed)), |p| {
            p.menu.as_mut().unwrap().labels.clear()
        }),
        ("the numbers", one(&|_, x| x.menu.as_ref().is_some_and(|m| m.numbers.is_some())), |p| p.menu.as_mut().unwrap().numbers = None),
        ("the label", one(&|_, x| x.label.is_some()), |p| p.label = None),
        ("read-only or hidden", one(&|_, x| x.label.is_some()), |p| p.read_only = true),
        ("its default varies", one(&|_, x| x.dynamic == ["default"]), |p| p.dynamic.clear()),
        ("was left out", one(&|_, x| !x.filtered.is_empty()), |p| p.filtered.clear()),
        ("the type", one(&|_, x| x.ty == "ParFloat"), |p| p.ty = "ParInt".into()),
        ("the page", one(&|_, x| x.style.is_some()), |p| p.style = None),
        ("a difference between", one(&|_, x| x.conflicts.iter().any(|c| !matches!(c.cause, Cause::Told(..)))), |p| p.conflicts.clear()),
        ("the menu item", one(&|_, x| x.conflicts.iter().any(|c| matches!(c.cause, Cause::Told(Property::Menu, _)))), |p| {
            p.conflicts.clear()
        }),
    ];
    let check = |what: &str, at: &str, c: &Catalog| {
        let lost = a.unexplained(bare, c);
        assert!(
            !lost.is_empty() && lost.iter().all(|l| l.starts_with(at)) && lost.iter().any(|l| l.contains(what)),
            "{what} at {at}: {lost:?}"
        );
    };
    for (what, (class, name), edit) in edits {
        let mut c = t.catalog.clone();
        edit(c.classes.get_mut(&class).unwrap().params.get_mut(&name).unwrap());
        check(what, &format!("{class}.{name}"), &c);
    }
    let class = |f: &dyn Fn(&Class) -> bool| t.catalog.classes.iter().find(|(n, k)| a.classes.contains_key(*n) && f(k)).unwrap().0.clone();
    type Change = fn(&mut Class);
    let changes: Vec<(&str, String, Change)> = vec![
        ("the parameter", class(&|k| !k.params.is_empty()), |k| drop(k.params.pop_first())),
        ("the parameter", class(&|k| !k.hidden.is_empty()), |k| drop(k.hidden.pop_first())),
        ("the group", class(&|k| !k.groups.is_empty()), |k| k.groups.clear()),
        ("the number of inputs", class(&|k| k.inputs.is_some()), |k| k.inputs = None),
        ("the number of outputs", class(&|k| k.inputs.is_some()), |k| k.observed.as_mut().unwrap().outputs = None),
        ("left out", class(&|_| true), |k| k.observed.as_mut().unwrap().left_out += 1),
        ("whether it has a text", class(&|_| true), |k| k.observed.as_mut().unwrap().content = Some("text".into())),
        ("whether a new one can be made", class(&|_| true), |k| k.observed.as_mut().unwrap().refused ^= true),
        ("its connectors", class(&|k| k.observed.as_ref().unwrap().hangs), |k| k.observed.as_mut().unwrap().hangs = false),
        ("the whole answer", class(&|_| true), |k| k.observed = None),
    ];
    for (what, name, change) in changes {
        let mut c = t.catalog.clone();
        change(c.classes.get_mut(&name).unwrap());
        check(what, &name, &c);
    }
    // One that was never asked, and one that is gone.
    let never = a.counted.keys().find(|n| !a.classes.contains_key(*n)).unwrap();
    let mut c = t.catalog.clone();
    c.classes.get_mut(never).unwrap().inputs.as_mut().unwrap().evidence = Evidence::Hint;
    check("the number of inputs", never, &c);
    c.classes.remove(never);
    check("the operator", never, &c);
}

/// A loss is no secret of the tests: `schema audit` names it. TouchDesigner gives a default here that does not fit its parameter.
#[test]
fn the_audit_names_what_got_lost() {
    let t = declared(None);
    let mut told = agrees(t, "mathCHOP");
    told.params.get_mut("chopop").unwrap().default = json!(7);
    let (d, file, _) = with_one_answer();
    let mut a = Answers::new(&t.catalog, false);
    a.classes.insert("mathCHOP".into(), told);
    ok(tdl::files::publish(&a.files(&file, &t.catalog, &ok(a.resolve(t.catalog.clone()))), true));
    assert_eq!(sources(&d), json!({"state": "consistent", "unexplained": ["mathCHOP.chopop: the default 7"]}));
}

/// What a TouchDesigner told names it, and no fact of one build or platform stands in the catalog of another one.
#[test]
fn every_measured_fact_names_the_touchdesigner_of_its_own_catalog() {
    fn measured<'a>(v: &'a Value, at: &str, out: &mut Vec<(String, &'a Value)>) {
        if v["evidence"] == "Observed" {
            out.push((at.into(), &v["source"]));
        }
        v.as_object().into_iter().flatten().for_each(|(k, v)| measured(v, &format!("{at}/{k}"), out));
    }
    let r = registry();
    for key in r.keys().unwrap() {
        let (c, a) = (r.catalog(Some(&key)).unwrap(), ok(Answers::beside(&r.file(Some(&key)))));
        let (v, own) = (json!(c.classes), json!(format!("TouchDesigner {}", c.target())));
        let mut all = vec![];
        measured(&v, "", &mut all);
        assert!(all.iter().all(|(_, s)| **s == own), "{key}: {:?}", all.iter().find(|(_, s)| **s != own));
        assert_eq!(a.is_some(), !all.is_empty(), "{key}: measured facts without answers beside the catalog");
        for (n, k) in &c.classes {
            assert!(
                k.observed.as_ref().is_none_or(|o| json!(o.source) == own && a.as_ref().is_some_and(|a| a.classes.contains_key(n))),
                "{key} {n}"
            );
        }
        for other in targets().iter().filter(|t| t.catalog.key() != key) {
            assert!(a.as_ref().is_none_or(|a| code(a.resolve(other.catalog.clone())) == "E401"), "{key} on {}", other.catalog.key());
        }
    }
}

/// A whole number that differs in its last digit is another one, also where a fraction could not tell them apart.
#[test]
fn a_loss_of_the_last_digit_is_found_where_the_parameter_can_hold_it() {
    let (t, _) = asked("mathCHOP", |v| {
        for (n, ty) in [("whole", "ParInt"), ("fraction", "ParFloat")] {
            v["params"][n] = json!({"type": ty, "label": n, "page": "New", "style": "Int", "default": 16777217, "range": [-16777217, 9007199254740993i64]});
        }
    });
    let bare = declared(None);
    let told = |name: &str| t.catalog.classes["mathCHOP"].params[name].clone();
    let lost = |name: &str, default: Value, range: Value| {
        let mut a = Answers::new(&bare.catalog, false);
        let mut k = agrees(bare, "mathCHOP");
        let ty = told(name).ty;
        let new = json!({"type": ty, "label": name, "page": "New", "style": "Int", "default": 16777217, "range": [-16777217, 9007199254740993i64]});
        k.params.insert(name.into(), serde_json::from_value(new).unwrap());
        a.note(rules(), &bare.catalog, "mathCHOP", k);
        let mut c = ok(a.resolve(bare.catalog.clone()));
        let p = c.classes.get_mut("mathCHOP").unwrap().params.get_mut(name).unwrap();
        (p.default.as_mut().unwrap().value, p.range.as_mut().unwrap().value) = (default, range);
        a.unexplained(&bare.catalog, &c).len()
    };
    let right = json!([-16777217, 9007199254740993i64]);
    for name in ["whole", "fraction"] {
        assert_eq!(lost(name, json!(16777217), right.clone()), 0, "{name}");
        // How it is written does not count.
        assert_eq!(lost(name, json!(16777217.0), right.clone()), 0, "{name}");
        assert_eq!(lost(name, json!(16777300), right.clone()), 1, "{name}");
    }
    assert_eq!(lost("whole", json!(16777216), right.clone()), 1);
    assert_eq!(lost("whole", json!(16777217), json!([-16777216, 9007199254740993i64])), 1);
    // Not even double precision can tell these apart.
    assert_eq!(lost("whole", json!(16777217), json!([-16777217, 9007199254740992i64])), 1);
    // Single precision holds the same number for both.
    assert_eq!(lost("fraction", json!(16777216), json!([-16777216, 9007199254740992i64])), 0);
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
