//! What a running TouchDesigner told about the items of menus: which are complete, which may grow, and what stays out as private.
use crate::common::answers::*;
use crate::common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::custom::Learned;
use tdl::learned::Answers;
use tdl::learning::{Creation, Learning};
use tdl::resolve::{Item, Resolution, State};
use tdl::schema::{Cause, Class, Evidence, ParKind, Params, Property, Target};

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
