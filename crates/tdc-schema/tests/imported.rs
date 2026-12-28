//! From the output of the extractor to a catalog: what the help says is kept, and where it disagrees with itself that is written down. The extractor
//! itself runs in `tests/extract.rs`.
use serde_json::{Value, json};
use tdc_schema::schema::{Adapters, Catalog, Evidence, NEIGHBOURS, Param, REPEATED};

#[track_caller]
fn ok<T>(r: tdc_syntax::diag::Res<T>) -> T {
    r.unwrap_or_else(|d| panic!("{d}"))
}

fn row(name: &str, label: &str, about: &str) -> Value {
    let mut v = json!({"name": name});
    for (k, x) in [("label", label), ("about", about)] {
        if !x.is_empty() {
            v[k] = json!(x);
        }
    }
    v
}

/// Rows whose label is the name in capitals.
fn rows(names: &[&str]) -> Vec<Value> {
    names.iter().map(|n| row(n, &n.to_uppercase(), "")).collect()
}

fn menu(ty: &str, lists: Vec<Vec<Value>>) -> Value {
    json!({"type": ty, "page": "Main", "style": ty.trim_start_matches("Par"), "lists": lists})
}

fn operator(params: Value, groups: Value) -> Value {
    json!({"family": "CHOP", "parent": "CHOP", "file": "x.py", "params": params, "groups": groups, "docs": {"title": "Page.htm"}})
}

fn import(operators: Value) -> Catalog {
    let types = json!({"ParMenu": "Par['str']", "ParStrMenu": "Par['str']", "ParStr": "Par['str']", "ParFloat": "Par['float']"});
    let raw = json!({"format": "tdl.extract/2", "build": "2099.1 Test Bed", "types": types, "operators": operators});
    ok(Catalog::import_with_texts(raw.to_string().as_bytes(), false).map(|x| x.0))
}

fn one(p: Value) -> Param {
    import(json!({"aCHOP": operator(json!({"p": p, "q": {"type": "ParStr", "style": "Str"}}), json!({}))})).classes["aCHOP"].params["p"]
        .clone()
}

/// The words of the conflicts. That the file gives back the same causes is part of every comparison.
fn said(p: &Param) -> Vec<String> {
    let again: Param = serde_json::from_value(json!(p)).unwrap();
    assert_eq!(again.conflicts, p.conflicts);
    p.conflicts.iter().map(|c| c.text.clone()).collect()
}

fn values(p: &Param) -> Vec<&str> {
    p.menu.iter().flat_map(|m| &m.values).map(String::as_str).collect()
}

#[test]
fn a_list_that_stands_there_twice_is_one_list() {
    // In one block, and in two blocks for one parameter.
    let twice = [rows(&["none", "cos", "sin"]), rows(&["none", "cos", "sin"])];
    for lists in [vec![twice.concat()], twice.to_vec()] {
        let p = one(menu("ParMenu", lists));
        assert_eq!((values(&p), said(&p)), (vec!["none", "cos", "sin"], vec![REPEATED.to_string()]));
        let m = p.menu.unwrap();
        assert!(!m.closed && m.evidence == Evidence::Hint && m.source == "Page.htm");
    }
}

#[test]
fn lists_that_differ_are_joined() {
    let p = one(menu("ParMenu", vec![rows(&["off", "system"]), vec![row("off", "OFF", ""), row("system on", "SYSTEM", "")]]));
    assert_eq!(values(&p), ["off", "system", "system on"]);
    assert_eq!(said(&p), [REPEATED, "the help gives several names for the item \"SYSTEM\": \"system\", \"system on\""]);
}

#[test]
fn one_name_for_several_items_is_kept_and_reported() {
    let p = one(menu("ParMenu", vec![vec![row("lt", "A < B", "less"), row("lt", "A <= B", "more"), row("gt", "A > B", "")]]));
    assert_eq!(values(&p), ["lt", "gt"]);
    assert_eq!(p.conflicts.len(), 1);
    assert!(p.conflicts[0].text.contains("\"A < B\", \"A <= B\"") && p.conflicts[0].text.contains("missing"), "{:?}", p.conflicts);
    assert_eq!(p.menu.unwrap().labels["lt"], "A < B");
}

#[test]
fn names_labels_and_descriptions_are_apart() {
    let p =
        one(menu("ParMenu", vec![vec![row("aa1", "1x (Off)", ""), row("aa2", "2x", "Two samples (default)"), row("same", "same", "")]]));
    let m = p.menu.clone().unwrap();
    assert_eq!(m.values, ["aa1", "aa2", "same"]);
    assert_eq!(json!(m.labels), json!({"aa1": "1x (Off)", "aa2": "2x"}));
    assert_eq!((m.named("2X"), m.named("3x")), (Some("aa2"), None));
    // Only an item that the help marks is a known default.
    assert_eq!(p.default.map(|d| (d.value, d.evidence)), Some((json!("aa2"), Evidence::Hint)));
    assert!(one(menu("ParMenu", vec![rows(&["a", "b"])])).default.is_none());
}

#[test]
fn neighbours_of_the_same_line_are_no_items() {
    let p = one(menu("ParMenu", vec![rows(&["on", "off", "p", "q"])]));
    assert_eq!((values(&p), said(&p)), (vec!["on", "off"], vec![NEIGHBOURS.to_string()]));
    // Without an item before them nothing is known, and that is no empty menu.
    let p = one(menu("ParMenu", vec![rows(&["p", "q"])]));
    assert!(p.menu.is_none() && said(&p) == [NEIGHBOURS]);
    // An item may be called like the parameter, or like another one.
    for names in [&["on", "p", "off"][..], &["on", "p"], &["on", "q"]] {
        let p = one(menu("ParMenu", vec![rows(names)]));
        assert_eq!((values(&p), p.conflicts.len()), (names.to_vec(), 0));
    }
}

#[test]
fn an_item_without_a_name_is_reported_and_left_out() {
    let p = one(menu("ParMenu", vec![vec![row("a", "A", ""), row("", "Nameless", "")]]));
    assert_eq!((values(&p), said(&p)), (vec!["a"], vec!["the help gives no name for the item \"Nameless\"".to_string()]));
}

#[test]
fn a_list_below_a_group_belongs_to_its_parameters() {
    let groups = |lists: Vec<Value>| json!({"p": {"type": "ParGroup", "members": ["p0", "p1"], "lists": [lists], "help_style": "Float"}});
    let params = json!({"p0": {"type": "ParMenu", "style": "Menu"}, "p1": {"type": "ParOdd", "style": null}});
    let c = import(json!({"aCHOP": operator(params.clone(), groups(rows(&["on", "off"])))}));
    let k = &c.classes["aCHOP"];
    assert_eq!(values(&k.params["p0"]), ["on", "off"]);
    assert_eq!(k.groups["p"], ["p0", "p1"]);
    // A type that no file declares: the style of the group is a hint, not a type.
    assert_eq!(
        (c.kind(&k.params["p1"]), c.likely(&k.params["p1"])),
        (tdc_schema::schema::ParKind::Unknown, Some(tdc_schema::schema::ParKind::Float))
    );
    assert_eq!(c.likely(&k.params["p0"]), None);
    // A group that only describes its members has no menu.
    let c = import(json!({"aCHOP": operator(params, groups(rows(&["p0", "p1"])))}));
    assert!(c.classes["aCHOP"].params["p0"].menu.is_none());
}

#[test]
fn a_missing_menu_is_taken_from_classes_that_agree() {
    let k = |lists: Vec<Vec<Value>>| operator(json!({"p": menu("ParMenu", lists)}), json!({}));
    let found = |others: &[&[&str]]| {
        let mut all = json!({"zCHOP": k(vec![])});
        for (i, names) in others.iter().enumerate() {
            all[format!("a{i}CHOP")] = k(vec![rows(names)]);
        }
        import(all).classes["zCHOP"].params["p"].clone()
    };
    let p = found(&[&["a", "b"], &["a", "b"]]);
    assert_eq!(values(&p), ["a", "b"]);
    let m = p.menu.unwrap();
    assert!(
        !m.closed && m.evidence == Evidence::Hint && m.source.contains("not listed for this class") && m.source.contains("a0CHOP, a1CHOP")
    );
    // One example is no rule, and neither are two that differ.
    assert!(found(&[&["a", "b"]]).menu.is_none());
    assert!(found(&[&["a", "b"], &["a", "b"], &["a", "c"]]).menu.is_none());
}

#[test]
fn a_text_with_a_menu_keeps_its_suggestions_and_never_closes() {
    let p = one(menu("ParStrMenu", vec![rows(&["P", "N"])]));
    assert_eq!(values(&p), ["P", "N"]);
    // Without a list there is nothing to miss.
    let p = one(menu("ParStrMenu", vec![]));
    assert!(p.menu.is_none() && p.conflicts.is_empty());
    let mut c: Value = serde_json::from_str(
        &import(json!({"aCHOP": operator(json!({"p": menu("ParStrMenu", vec![rows(&["P"])])}), json!({}))})).to_json(),
    )
    .unwrap();
    c["classes"]["aCHOP"]["params"]["p"]["menu"]["closed"] = json!(true);
    c["classes"]["aCHOP"]["params"]["p"]["menu"]["evidence"] = json!("Declared");
    assert_eq!(Catalog::parse(c.to_string().as_bytes()).unwrap_err().code, "E401");
}

#[test]
fn output_of_an_older_extractor_is_refused() {
    let raw = json!({"build": "2099.1 Test Bed", "types": {}, "operators": {}});
    let d = Catalog::import_with_texts(raw.to_string().as_bytes(), false).map(|x| x.0).unwrap_err();
    assert!(d.code == "E401" && d.message.contains("schema generate"), "{}", d.message);
}

/// A catalog with its texts, complete or not.
fn target(operators: Value, complete: bool) -> (tdc_schema::schema::Texts, Catalog) {
    let raw = json!({"format": "tdl.extract/2", "build": "2099.1 Test Bed", "types": {"ParMenu": "Par['str']", "ParFloat": "Par['float']"}, "operators": operators});
    let (c, t) = ok(Catalog::import_with_texts(raw.to_string().as_bytes(), complete));
    (t, c)
}

#[test]
fn descriptions_stand_apart_and_equal_ones_once() {
    let mut p = menu("ParMenu", vec![vec![row("a", "Label A", "The same  text."), row("b", "", "")]]);
    p["label"] = json!("The Mode");
    p["help"] = json!("The same text.");
    let group = json!({"type": "ParGroup", "members": ["t1", "t2"], "label": "Pair", "help": "Two numbers that belong together. More about them.",
        "lists": [[row("t1", "First", "The first number.")]]});
    let float = json!({"type": "ParFloat", "style": "Float"});
    let mut op = operator(json!({"p": p, "t1": float, "t2": float, "u": float}), json!({"t": group}));
    op["label"] = json!("Try");
    op["docs"]["summary"] = json!("Tries something out for a test.");
    op["docs"]["inputs"] = json!({"0": "What comes in."});
    let (t, c) = target(json!({"aCHOP": op}), false);
    assert!(!c.to_json().contains("The same") && c.to_json().contains("Label A"));
    assert_eq!(t.to_json().matches("The same text.").count(), 1);
    assert_eq!(ok(tdc_schema::schema::Texts::parse(t.to_json().as_bytes())), t);
    assert_eq!((t.class("aCHOP").label, t.class("aCHOP").about), ("Try", "Tries something out for a test."));
    assert_eq!(t.inputs("aCHOP").collect::<Vec<_>>(), [(0, "What comes in.")]);
    assert_eq!((t.class("bCHOP").about, t.inputs("bCHOP").count()), ("", 0));

    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("td-x.json");
    let beside = tdc_schema::schema::Texts::beside(&file);
    assert_eq!(beside.file_name().unwrap(), "td-x.help.json");
    let spare = d.path().join("other.help.json");
    std::fs::write(&beside, t.to_json()).unwrap();
    let rules = || {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/adapters/stage-a.json");
        let mut a = ok(Adapters::load(file.as_ref()));
        a.builds = vec!["2025.33550".into()];
        a.assumed_for(&c).0
    };
    let whole = |c: Catalog| ok(tdc_schema::schema::Target::new(c, rules())).with_texts(vec![beside.clone(), spare.clone()]);
    let x = whole(c.clone());
    let told = |n: &str| (x.told("aCHOP", n).label, x.told("aCHOP", n).about);
    assert_eq!(told("p"), ("The Mode", "The same text."));
    assert_eq!((x.told_item("aCHOP", "p", "a"), x.told_item("aCHOP", "p", "b")), ("The same text.", ""));
    // A member is described by its row, or else by its group. Where nobody says anything there is nothing.
    assert_eq!((told("t1"), told("t2")), (("First", "The first number."), ("Pair", "Two numbers that belong together.")));
    assert_eq!((told("u"), told("none")), (("", ""), ("", "")));
    // Somebody who writes what the interface shows is understood.
    assert_eq!(x.meant("aCHOP", "the-mode").as_deref(), Some("p"));
    assert_eq!(x.meant("aCHOP", "t3").as_deref(), Some("t1"));
    // Texts of another build explain nothing here, and neither does a broken file. Both are said and stop nothing.
    let other = whole(Catalog { build: "2099.1".into(), platform: "Other".into(), ..c.clone() });
    assert!(other.told("aCHOP", "p").about.is_empty() && other.texts().problem.as_ref().unwrap().contains("not 2099.1 Other"));
    std::fs::write(&beside, "{").unwrap();
    assert!(whole(c.clone()).texts().problem.is_some());
    // Those of a similar build are better than none, and they say where they come from.
    std::fs::write(&spare, t.to_json().replace("2099.1", "2098.7")).unwrap();
    let y = whole(c.clone());
    assert_eq!(
        (y.told("aCHOP", "p").about, y.texts().problem.as_ref().unwrap().contains("the help of 2098.7 Test Bed")),
        ("The same text.", true)
    );
    std::fs::remove_file(&spare).unwrap();
    std::fs::remove_file(&beside).unwrap();
    assert!(whole(c.clone()).texts().problem.as_ref().unwrap().contains("schema generate"));
}

#[test]
fn a_better_description_changes_no_fingerprint() {
    let with = |label: &str, about: &str| {
        let mut p = menu("ParMenu", vec![vec![row("lt", label, about), row("lt", &format!("{label}!"), ""), row("gt", "B", about)]]);
        (p["label"], p["help"]) = (json!(label), json!(about));
        let mut op = operator(json!({"p": p}), json!({}));
        (op["summary"], op["label"]) = (json!(about), json!(label));
        target(json!({"aCHOP": op}), false)
    };
    let ((t1, a), (t2, b)) = (with("A", "One."), with("Another", "Quite another text."));
    assert_ne!(t1, t2);
    assert_ne!(a, b, "labels stand in the catalog");
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert!(tdc_schema::schema::Differences::between(&a, &b).changes.is_empty());
}
