//! How well each fact is known after the answers of a TouchDesigner, and that nothing gets lost on the way without a reason.
use crate::common::answers::sources;
use crate::common::answers::*;
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::custom::Learned;
use tdl::learned::Answers;
use tdl::resolve::{Item, Resolution, State};
use tdl::schema::{Catalog, Cause, Class, Discrepancy, Evidence, Outcome, ParKind, Param, Property, Target};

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
