//! TDXN documents and snapshot import. Every host state here is written by hand or generated; none was
//! observed in TouchDesigner.
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::graph::Graph;
use tdl::import::{Imported, import};
use tdl::plan::{Request, build};
use tdl::schema::ParKind;
use tdl::snapshot::{Object, Snapshot, owner_tag};
use tdl::tdxn;

fn fixture(name: &str) -> Value {
    serde_json::from_str(&read(&format!("tests/fixtures/{name}"))).expect("fixture is JSON")
}

fn stage(gain: &str) -> Value {
    let g = graph(&read("examples/offline/stage.tdl").replace(":gain 2.0", &format!(":gain {gain}")));
    ok(tdxn::export(&ok(tdxn::snapshot_of(&g)), "tdl-spec/0.2", target()))
}

fn doc(operators: Value) -> Value {
    json!({"format": "tdxn", "version": "2.2", "generator": "test", "td_build": "2025.33550", "network_path": ROOT,
        "options": {"include_dat_content": false}, "operators": operators})
}

fn with(mut d: Value, key: &str, v: Value) -> Value {
    d[key] = v;
    d
}

fn parsed(d: &Value) -> Snapshot {
    ok(tdxn::read(d, "main", target()))
}

// ---------------------------------------------------------------- emission

#[test]
fn stage_documents_equal_the_fixtures() {
    let d = stage("2.0");
    assert_eq!(d, fixture("stage.json"));
    assert_eq!(ok(tdxn::parse(&tdxn::yaml(&d))), d);
    assert_eq!(ok(tdxn::parse(&read("examples/offline/stage.tdxn"))), d);
    let call = json!({"name": "import_network", "arguments": {"target_path": d["network_path"], "tdn": d, "clear_first": false}});
    assert_eq!(call, fixture("create.mcp.json"));
    assert_eq!(stage("3.0"), fixture("stage_after.json"));
    for d in [stage("2.0"), stage("3.0")] {
        ok(tdxn::check(&d, target()));
    }
}

#[test]
fn semantic_check_rejects_what_the_schema_accepts() {
    let op = |name: &str, class: &str| json!({"name": name, "type": class});
    let ok_op = op("a", "constantCHOP");
    let nested = |children: Value| json!([{"name": "box", "type": "baseCOMP", "children": children}]);
    for (what, ops, want) in [
        ("invented class", json!([op("a", "imaginaryCHOP")]), "E301"),
        ("unknown parameter", json!([{"name": "a", "type": "mathCHOP", "parameters": {"gian": 2.0}}]), "E302"),
        ("dangling wire", json!([ok_op, {"name": "b", "type": "nullCHOP", "inputs": ["ghost"]}]), "E320"),
        ("dangling full path", json!([{"name": "b", "type": "nullCHOP", "inputs": [format!("{ROOT}/ghost")]}]), "E320"),
        ("dangling wire object", json!([{"name": "b", "type": "nullCHOP", "inputs": [{"source": "ghost", "out": 1}]}]), "E320"),
        ("dangling component wire", json!([{"name": "b", "type": "geometryCOMP", "comp_inputs": ["ghost"]}]), "E320"),
        ("duplicate name", json!([ok_op, op("a", "nullCHOP")]), "E202"),
        ("invalid name", json!([op("a b", "nullCHOP")]), "E202"),
        ("nested class", nested(json!([op("x", "imaginaryTOP")])), "E301"),
        ("nested parameter", nested(json!([{"name": "x", "type": "nullTOP", "parameters": {"zzz": 1}}])), "E302"),
        // Wires never cross a component border, so an outer name does not help.
        ("nested wire", nested(json!([{"name": "x", "type": "nullTOP", "inputs": ["box"]}])), "E320"),
        ("nested duplicate", nested(json!([op("x", "nullTOP"), op("x", "nullTOP")])), "E202"),
    ] {
        let d = doc(ops);
        ok(tdxn::read(&d, "main", target()).map(|_| ()).or_else(|e| if e.code == "E330" { Err(e) } else { Ok(()) }));
        assert_eq!(code(tdxn::check(&d, target())), want, "{what}");
    }
    let shared = with(doc(json!([ok_op])), "type_defaults", json!({"constantCHOP": {"parameters": {"zzz": 1}}}));
    assert_eq!(code(tdxn::check(&shared, target())), "E302");
    for (what, d) in [
        ("extra key", with(doc(json!([])), "surprise", json!(1))),
        ("missing type", doc(json!([{"name": "a"}]))),
        ("null parameter", doc(json!([{"name": "a", "type": "mathCHOP", "parameters": {"gain": null}}]))),
        ("wrong format", with(doc(json!([])), "format", json!("toe"))),
        ("children as text", doc(json!([{"name": "a", "type": "baseCOMP", "children": "x"}]))),
        ("nested extra key", doc(nested(json!([{"name": "x", "type": "nullTOP", "surprise": 1}])))),
    ] {
        assert_eq!(code(tdxn::check(&d, target())), "E330", "{what}");
        assert_eq!(code(tdxn::read(&d, "main", target())), "E330", "{what}");
    }
}

#[test]
fn constant_strings_never_become_code() {
    for text in ["=op('x').par.y", "~op('x').par.y", "=", "~"] {
        let src =
            format!("(module t)\n(defpatch main [] (outputs :v (td/constantCHOP :id \"a\" :const0name {})))", tdl::syntax::quote(text));
        // A program may say such a text, and the bridge takes it as one. Only a document cannot hold it.
        let g = ok(native_with(&src, tdl::lower::Level::Native, &[], BTreeMap::new())).graph;
        assert_eq!(code(tdxn::snapshot_of(&g).and_then(|s| tdxn::export(&s, "t", target()))), "E610", "{text}");
        let mut s = host(vec![object("a", "constantCHOP")]);
        s.objects[0].params.insert("const0name".into(), json!({"mode": "constant", "value": text}));
        assert_eq!(code(tdxn::export(&s, "t", target())), "E610", "{text}");
    }
    let mut s = host(vec![object("a", "constantCHOP")]);
    s.objects[0].params.insert("const0name".into(), json!({"mode": "constant", "value": " =1"}));
    assert_eq!(ok(tdxn::export(&s, "t", target()))["operators"][0]["parameters"]["const0name"], " =1");
    s.objects[0].params.insert("const0name".into(), json!({"mode": "export", "source": "b", "channel": 0}));
    assert_eq!(code(tdxn::export(&s, "t", target())), "E460");
}

#[test]
fn yaml_keeps_strings_that_look_like_other_types() {
    let words = [
        "on",
        "off",
        "yes",
        "No",
        "y",
        "null",
        "~x",
        "",
        " ",
        "1",
        "1.0",
        "1e3",
        "0x1F",
        "0o7",
        "012",
        "1_000",
        "12:30:45",
        "2024-01-02",
        ".5",
        ".nan",
        "- a",
        "a: b",
        "#c",
        "a #c",
        "é\u{2028}",
        "tab\t",
        "l1\nl2\n",
        "\u{1}",
        "*a",
        "&a",
        "!t",
        "%",
        "@",
        "`",
        "<<",
        "=",
    ];
    let params: Map<String, Value> = words.iter().enumerate().map(|(i, w)| (format!("p{i}"), json!(w))).collect();
    let d = doc(json!([{"name": "on", "type": "textDAT", "parameters": params}]));
    assert_eq!(ok(tdxn::parse(&tdxn::yaml(&d))), d);
}

// ---------------------------------------------------------------- reading

fn wire(w: &Value) -> Value {
    match w["out"].as_f64() {
        Some(out) if out > 0.0 => json!([w["source"], out]),
        _ if w.is_object() => json!([w["source"], 0.0]),
        _ if w.is_string() => json!([w, 0.0]),
        _ => Value::Null,
    }
}

fn parameter(v: &Value) -> Value {
    match (v.as_f64(), v["expr"].as_str(), v["bind"].as_str()) {
        (Some(x), ..) => json!(x),
        (_, Some(e), _) => json!(format!("={e}")),
        (_, _, Some(e)) => json!(format!("~{e}")),
        _ => v.clone(),
    }
}

/// Meaning of a document, computed without the reader: defaults applied, legacy spellings removed.
fn meaning(d: &Value) -> Value {
    let mut d = d.clone();
    let defaults = d.as_object_mut().unwrap().remove("type_defaults").unwrap_or(Value::Null);
    for k in ["version", "generator", "format"] {
        d.as_object_mut().unwrap().remove(k);
    }
    plain(&mut d["operators"], &defaults);
    d
}

fn plain(ops: &mut Value, defaults: &Value) {
    for op in ops.as_array_mut().unwrap() {
        let class = op["type"].as_str().unwrap().to_string();
        let op = op.as_object_mut().unwrap();
        let mut params = Map::new();
        for (k, v) in defaults[&class].as_object().into_iter().flatten() {
            if k == "parameters" {
                params = v.as_object().unwrap().clone();
            } else {
                op.entry(k).or_insert(v.clone());
            }
        }
        params.extend(op.remove("parameters").and_then(|p| p.as_object().cloned()).unwrap_or_default());
        op.insert("parameters".into(), params.iter().map(|(k, v)| (k.clone(), parameter(v))).collect());
        let mut slots = BTreeMap::new();
        for (i, w) in op.remove("inputs").iter().filter_map(Value::as_array).flatten().enumerate() {
            slots.insert(w["index"].as_f64().map_or(i, |x| x as usize), wire(w));
        }
        slots.retain(|_, w| !w.is_null());
        op.insert("inputs".into(), json!(slots.into_iter().collect::<Vec<_>>()));
        if op.get("dat_content_format").is_none_or(|f| f == "text")
            && let Some(lines) = op.get("dat_content").and_then(Value::as_array).cloned()
            && lines.iter().all(Value::is_string)
        {
            op.insert("dat_content".into(), json!(lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")));
            op.insert("dat_content_format".into(), json!("text"));
        }
        if let Some(p) = op.get_mut("position") {
            *p = p.as_array().unwrap().iter().map(|x| json!(x.as_f64())).collect();
        }
        if let Some(c) = op.get_mut("children") {
            plain(c, defaults);
        }
    }
}

fn rich() -> Value {
    let d = doc(json!([
        {"name": "src", "type": "constantCHOP", "position": [-10, 20.5], "parameters": {"const0value": 1, "const0name": "x"}, "tags": ["t"], "comment": "é"},
        {"name": "ctl", "type": "baseCOMP", "color": [0.1, 0.2, 0.3], "flags": ["-viewer", "display"],
            "custom_pars": {"Main": [{"name": "Gain", "style": "Float", "max": 4, "value": 0.5}], "Shared": {"$t": "tpl", "Speed": "=me.time.frame"}},
            "storage": {"k": [1, null, {"$type": "tuple", "$value": [1, 2]}]}, "startup_storage": {"s": true},
            "children": [{"name": "deep", "type": "nullTOP", "parameters": {"npasses": 2}}], "annotations": [{"name": "n", "mode": "comment", "size": [10, 20], "text": "hi"}]},
        {"name": "math1", "type": "mathCHOP", "inputs": [null, "src", {"source": "src", "out": 0}, {"source": "ctl", "out": 2}, {"source": "src", "index": 6}],
            "parameters": {"gain": "=op('ctl').par.Gain", "postoff": "~op('src').par.const0value"}},
        {"name": "math2", "type": "mathCHOP", "parameters": {"gain": {"expr": "me.digits"}, "preoff": {"bind": "op('src').par.const0value"}, "chopop": "mul"}},
        {"name": "null1", "type": "nullCHOP", "inputs": [{"index": 0, "source": "math2"}], "flags": {"bypass": true}, "size": [100, 60]},
        {"name": "text1", "type": "textDAT", "dat_content": "a = 1\nprint(a)\n", "dat_content_format": "text"},
        {"name": "text2", "type": "textDAT", "dat_content": ["l1", "l2"]},
        {"name": "table1", "type": "tableDAT", "dat_content": [["a", "b"], ["1", "2"]], "dat_content_format": "table"},
        {"name": "odd", "type": "imaginaryCHOP", "inputs": ["src"], "parameters": {"whatever": true}},
        {"name": "info", "type": "infoDAT", "dat_read_only": true, "dock": "math1"}
    ]));
    let d = with(
        d,
        "type_defaults",
        json!({"mathCHOP": {"parameters": {"gain": 9, "interppars": true}, "flags": ["viewer"], "size": [130, 90], "color": [0, 0.5, 1], "tags": ["m"]}}),
    );
    let d = with(d, "options", json!({"include_dat_content": true, "include_storage": true}));
    let d = with(d, "annotations", json!([{"name": "note", "mode": "networkbox", "size": [1, 2], "opacity": 0.5}]));
    let d = with(d, "par_templates", json!({"tpl": [{"name": "Speed", "style": "Float"}]}));
    with(with(d, "custom_pars", json!([{"name": "Old", "style": "Int", "value": 3}])), "storage", json!({"any": {"deep": [1.5]}}))
}

#[test]
fn reading_interprets_known_parts_and_preserves_the_rest() {
    let d = rich();
    let s = parsed(&d);
    let o = |n: &str| s.object(n).unwrap();
    let constant = |v: Value| json!({"mode": "constant", "value": v});
    assert_eq!(o("src").params["const0value"], constant(json!(1.0)));
    assert_eq!(o("src").position, Some([-10.0, 20.5]));
    assert_eq!(o("math1").params["gain"], json!({"mode": "expression", "expr": "op('ctl').par.Gain"}));
    assert_eq!(o("math1").params["postoff"], json!({"mode": "bind", "expr": "op('src').par.const0value"}));
    assert_eq!(o("math1").params["interppars"], constant(json!(true)));
    assert_eq!(o("math2").params["gain"], json!({"mode": "expression", "expr": "me.digits"}));
    assert_eq!(o("math2").params["preoff"]["mode"], "bind");
    let src = json!({"src": "src", "out": 0});
    assert_eq!(o("math1").inputs, [Value::Null, src.clone(), src.clone(), json!({"src": "ctl", "out": 2}), Value::Null, Value::Null, src]);
    assert_eq!(o("null1").inputs, [json!({"src": "math2", "out": 0})]);
    assert_eq!(o("text1").content.as_deref(), Some("a = 1\nprint(a)\n"));
    assert_eq!(o("text2").content.as_deref(), Some("l1\nl2"));
    assert_eq!((o("table1").content.as_deref(), &o("table1").opaque), (Some("a\tb\n1\t2"), &Value::Null));
    assert_eq!(o("math2").opaque["tdxn"]["color"], json!([0, 0.5, 1]));
    for k in ["custom_pars", "storage", "startup_storage", "annotations", "flags"] {
        assert_eq!(o("ctl").opaque["tdxn"][k], d["operators"][1][k], "{k}");
    }
    // A component is read with its network.
    assert_eq!((o("ctl").opaque["tdxn"].get("children"), o("ctl").logical_id.as_deref()), (None, Some("main/ctl/@")));
    assert_eq!((&o("ctl/deep").params["npasses"], o("ctl/deep").logical_id.as_deref()), (&constant(json!(2)), Some("main/ctl/@/deep")));
    assert_eq!(o("null1").opaque["tdxn"]["flags"], json!({"bypass": true}));
    for k in ["annotations", "par_templates", "custom_pars", "storage", "options"] {
        assert_eq!(s.opaque["tdxn"][k], d[k], "{k}");
    }
    // Nothing may claim an operator that no program can contain.
    assert_eq!((o("odd").logical_id.as_deref(), o("src").logical_id.as_deref()), (None, Some("main/src")));
    assert!(s.synthetic_identity && s.objects.iter().all(|o| o.handle.is_none() && o.owner.is_none()));
}

/// A document holds the text of a parameter, so dots mean what they mean in the host: they start at the operator itself.
#[test]
fn dots_in_a_component_name_the_component_around() {
    let read = |text: &str| {
        let m = json!([{"name": "m", "type": "infoCHOP", "parameters": {"op": text}}]);
        let d = doc(json!([{"name": "leg", "type": "baseCOMP", "children": [{"name": "knee", "type": "baseCOMP", "children": m}]}]));
        let s = parsed(&d);
        let name = s.object("leg/knee/m").unwrap().params["op"]["value"].as_str().unwrap().to_string();
        let again = ok(tdxn::export(&s, "t", target()));
        (name, again["operators"][0]["children"][0]["children"][0]["parameters"]["op"].as_str().unwrap().to_string())
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(read(".."), pair("leg/knee", "../knee"));
    assert_eq!(read("../.."), pair("leg", "../../leg"));
    assert_eq!(read("../knee"), pair("leg/knee", "../knee"));
    assert_eq!(read("../.. n"), pair("leg leg/knee/n", "../../leg n"));
    // What leaves the document, and patterns, stay as they are.
    for text in ["../../..", "../../../x", "/other/x", "geo* ^geo7"] {
        assert_eq!(read(text), pair(text, text));
    }
}

#[test]
fn documents_survive_reading_and_the_second_round_is_a_fixed_point() {
    for d in [rich(), fixture("stage.json"), doc(json!([])), with(rich(), "format", json!("tdn"))] {
        let document = |s: &Snapshot| ok(tdxn::export(s, "round", target()));
        let one = document(&parsed(&d));
        assert_eq!(meaning(&one), meaning(&d));
        let two = document(&parsed(&one));
        assert_eq!(two, one);
        assert_eq!(parsed(&one).revision(), parsed(&two).revision());
        assert_eq!(ok(tdxn::parse(&tdxn::yaml(&one))), one);
    }
}

#[test]
fn integral_floats_are_integers_in_wires() {
    let d = ok(tdxn::parse(&tdxn::yaml(&doc(json!([]))).replace(
        "operators: []",
        "operators:\n- {name: a, type: constantCHOP}\n- {name: b, type: mathCHOP, inputs: [{source: a, index: 2.0, out: 1.0}]}",
    )));
    assert_eq!(parsed(&d).object("b").unwrap().inputs, [Value::Null, Value::Null, json!({"src": "a", "out": 1})]);
}

#[test]
fn malformed_input_is_an_error_and_never_a_panic() {
    for text in [
        "",
        "a: [",
        "\t- x",
        "{\"format\": ",
        "&a [*a]",
        "- 1\n- 2",
        "null",
        "a: 1\na: 2",
        "1: 2",
        "? [a]\n: b",
        "x: !!binary zz",
        "\u{0}",
        "%YAML 9.9\n---\n",
        "a: &a [*b]",
    ] {
        if let Ok(v) = tdxn::parse(text) {
            assert_eq!(code(tdxn::read(&v, "main", target())), "E330", "{text:?}");
            assert_eq!(code(tdxn::check(&v, target())), "E330", "{text:?}");
        }
    }
    // What the reader does not hold is a limit of its own, and no fault of the document.
    for w in [json!({"source": "a", "index": u64::MAX}), json!({"source": "a", "index": 1e30}), json!({"source": "a", "index": 4096})] {
        let d = doc(json!([{"name": "a", "type": "constantCHOP"}, {"name": "b", "type": "mathCHOP", "inputs": [w]}]));
        assert_eq!(code(tdxn::read(&d, "main", target())), "E460");
    }
    let twice = json!([{"source": "a", "index": 1}, "a"]);
    assert_eq!(code(tdxn::read(&doc(json!([{"name": "b", "type": "mathCHOP", "inputs": twice}])), "main", target())), "E320");
    // Every node of a rich document is replaced by every kind of wrong value.
    fn paths(v: &Value, at: String, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => m.iter().for_each(|(k, x)| paths(x, format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")), out)),
            Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| paths(x, format!("{at}/{i}"), out)),
            _ => {}
        }
        out.push(at);
    }
    let base = rich();
    let mut all = vec![];
    paths(&base, String::new(), &mut all);
    for p in &all {
        for bad in [json!(null), json!(true), json!(-1), json!(1e300), json!("="), json!([]), json!([[]]), json!({}), json!({"expr": 1})] {
            let mut d = base.clone();
            *d.pointer_mut(p).unwrap() = bad;
            let _ = tdxn::check(&d, target());
            if let Ok(s) = tdxn::read(&d, "main", target()) {
                let _ = tdxn::export(&s, "t", target());
                let i = ok(import(&s, "m", "main", target()));
                assert_eq!(ok(restored(&i.overlay)), s, "{p}");
            }
        }
    }
}

// ---------------------------------------------------------------- import

fn object(name: &str, class: &str) -> Object {
    Object { name: name.into(), class: class.into(), ..Object::default() }
}

fn set(mut o: Object, k: &str, v: Value) -> Object {
    o.params.insert(k.into(), json!({"mode": "constant", "value": v}));
    o
}

fn drive(mut o: Object, k: &str, v: Value) -> Object {
    o.params.insert(k.into(), v);
    o
}

fn wired(mut o: Object, src: &[Option<(&str, u64)>]) -> Object {
    o.inputs = src.iter().map(|w| w.map_or(Value::Null, |(s, out)| json!({"src": s, "out": out}))).collect();
    o
}

/// A user network as a host reports it: nobody has claimed the operators yet.
fn host(objects: Vec<Object>) -> Snapshot {
    let mut s = Snapshot::empty(ROOT, "p1", "s1", "2025.33550");
    s.objects = objects;
    for (i, o) in s.objects.iter_mut().enumerate() {
        o.handle = Some(format!("h{i}"));
        o.defaults_observed = true;
        o.evaluated.insert("sample".into(), json!(i as f64 / 3.0));
    }
    s
}

/// The import on the build that told how many wires its operators take. Only there a wrong number keeps an operator out of the program.
#[track_caller]
fn counted(s: &Snapshot) -> Imported {
    ok(import(&Snapshot { build: "2025.33230".into(), ..s.clone() }, "imported", "main", measured()))
}

/// Imports, compiles, restores and plans. Returns the import and the compiled graph.
#[track_caller]
fn accept(s: &Snapshot) -> (Imported, Graph) {
    let i = ok(import(s, "imported", "main", target()));
    assert_eq!(i, ok(import(s, "imported", "main", target())), "import is deterministic");
    let back = ok(restored(&i.overlay));
    assert_eq!(&back, s);
    let text = serde_json::to_string(&i.overlay).unwrap();
    assert_eq!(&ok(restored(&serde_json::from_str(&text).unwrap())), s);
    let g = ok(native_with(&i.source, tdl::lower::Level::Native, &[], BTreeMap::new()).map_err(|mut d| {
        d.message += &format!("\n{}", i.source);
        d
    }))
    .graph;
    let mut live = s.clone();
    // Adoption is a separate decision. The preview assumes that it has already happened.
    live.synthetic_identity = true;
    tdxn::assume_identity(&mut live, &g);
    let g = tdl::sync::steady(&g, None, &live, target());
    let none = BTreeSet::new();
    let p = ok(build(&Request { graph: &g, live: &live, target: target(), deletes: &none, approvals: &none }));
    assert!(p.operations.is_empty(), "{:?}\n{}", p.operations, i.source);
    for n in &g.nodes {
        assert!(s.object(&n.name).is_some_and(|o| o.class == n.class));
    }
    // Operators that are missing from the program are named in the report.
    for o in s.objects.iter().filter(|o| g.nodes.iter().all(|n| n.name != o.name)) {
        assert!(
            i.report.iter().any(|l| l.starts_with(&format!("{}: ", o.name)) && l.ends_with("stays in the overlay")),
            "{} is not reported",
            o.name
        );
    }
    (i, g)
}

#[track_caller]
fn reported(i: &Imported, prefix: &str, text: &str) {
    assert!(i.report.iter().any(|l| l.starts_with(prefix) && l.contains(text)), "no `{prefix} .. {text}` in {:#?}", i.report);
}

#[test]
fn stage_document_imports_as_readable_source() {
    let (i, _) = accept(&parsed(&fixture("stage.json")));
    assert!(
        i.source.ends_with(
            "(defpatch main []
  (let [source1 (td/constantCHOP :id \"source1\" :const0value 0.25)
        scale1 (td/mathCHOP :id \"scale1\" :inputs [source1] :gain 2.0)
        result1 (td/nullCHOP :id \"result1\" :inputs [scale1])]
    (outputs :result1 result1)))\n"
        ),
        "{}",
        i.source
    );
    assert_eq!(i.report, ["operator positions have no language form; kept in the overlay"]);
}

#[test]
fn order_is_topological_and_otherwise_original() {
    let s = host(vec![
        wired(object("last", "mathCHOP"), &[Some(("mid", 0)), None, Some(("b", 0))]),
        object("b", "constantCHOP"),
        wired(object("mid", "nullCHOP"), &[Some(("a", 0))]),
        object("a", "constantCHOP"),
        object("alone", "constantCHOP"),
    ]);
    let (i, g) = accept(&s);
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["b", "a", "mid", "last", "alone"]);
    assert!(i.source.contains(":inputs [mid (none) b]"), "{}", i.source);
    assert!(i.source.contains("(outputs :last last :alone alone)"), "{}", i.source);
    reported(&i, "5 operators have no confirmed identity", "");
}

#[test]
fn constants_keep_their_exact_values() {
    let mut o = object("a", "constantCHOP");
    for (k, v) in [
        ("const0value", json!(3)),
        ("start", json!(0.1)),
        ("end", json!(0.123456789012345)),
        ("rate", json!(1e300)),
        ("defval", json!(-1e-7)),
    ] {
        o = set(o, k, v);
    }
    o = set(set(set(o, "first", json!(-4.0)), "single", json!(1)), "const0name", json!("a \"b\"\n\\ é"));
    let m = set(set(object("m", "noiseCHOP"), "type", json!("sparse")), "scope", json!("*"));
    let (i, g) = accept(&host(vec![o, m]));
    for part in [
        ":const0value 3.0",
        ":start 0.1",
        ":end a.end",
        "(def a.end F64 0.123456789012345)",
        "(def a.rate F64 1e300)",
        ":defval -1e-7",
        ":first -4",
        ":single true",
        ":type \"sparse\"",
        ":scope \"*\"",
    ] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
    assert!(g.nodes.iter().flat_map(|n| n.params.values()).all(|d| matches!(d, tdl::graph::Driver::Constant { .. })));
}

#[test]
fn values_without_an_exact_form_are_kept() {
    let mut o = object("a", "constantCHOP");
    for (k, v) in [
        ("const0value", json!("text")),
        ("rate", json!(9007199254740993i64)),
        ("first", json!(1.5)),
        ("snap", json!(0)),
        ("const0name", json!("=1")),
        ("exporttable", json!("")),
        ("left", json!(null)),
    ] {
        o = set(o, k, v);
    }
    let (i, _) = accept(&host(vec![set(o, "Custom", json!(1))]));
    assert!(i.source.contains(":const0name \"=1\""), "{}", i.source);
    for k in ["const0value", "rate", "first", "snap", "exporttable", "left"] {
        assert!(i.source.contains(&format!(":{k} (keep-observed)")), "{k}\n{}", i.source);
        reported(&i, &format!("a.{k}: "), "original in the overlay");
    }
    assert!(!i.source.contains("Custom"));
    reported(&i, "a.Custom: ", "declares no such parameter");
}

#[test]
fn code_is_kept_as_observed_and_never_printed() {
    let secret = "__import__('os').remove('x')";
    let mut m = wired(object("m", "mathCHOP"), &[Some(("a", 0))]);
    for (k, v) in [
        ("gain", json!({"mode": "expression", "expr": secret})),
        ("postoff", json!({"mode": "bind", "expr": "op('a').par.const0value"})),
        ("preoff", json!({"mode": "export", "source": "a", "channel": 0})),
        ("fromrange1", json!({"mode": "mystery", "payload": [secret]})),
        ("fromrange2", json!(secret)),
    ] {
        m = drive(m, k, v);
    }
    let mut t = object("t", "textDAT");
    t.content = Some(secret.into());
    let (i, _) = accept(&host(vec![object("a", "constantCHOP"), m, t]));
    assert!(!i.source.contains("os') ") && !i.source.contains("remove"), "{}", i.source);
    assert_eq!(i.source.matches("(keep-observed)").count(), 5);
    for (k, why) in [
        ("gain", "expression"),
        ("postoff", "bind"),
        ("preoff", "export"),
        ("fromrange1", "not interpreted"),
        ("fromrange2", "not interpreted"),
    ] {
        reported(&i, &format!("m.{k}: "), why);
    }
    reported(&i, "t: ", "text content");
    assert_eq!(i.overlay["snapshot"]["objects"][1]["params"]["gain"]["expr"], secret);
}

#[test]
fn operators_that_run_code_come_in_only_from_the_declared_policy_on() {
    let s = host(vec![
        set(object("glsl1", "glslTOP"), "pixeldat", json!("frag")),
        object("frag", "textDAT"),
        wired(object("n", "nullTOP"), &[Some(("glsl1", 0))]),
        set(set(object("ev", "eventCHOP"), "callbacks", json!("frag")), "speed", json!(2)),
    ]);
    let (i, g) = accept(&s);
    assert_eq!(g.nodes.len(), 3);
    assert!(
        i.source.contains(":inputs [(external \"glsl1\" td/glslTOP)]") && i.source.contains(":callbacks (keep-observed) :speed 2.0"),
        "{}",
        i.source
    );
    reported(&i, "glsl1: ", "runs user code");
    reported(&i, "ev.callbacks: ", "selects code");
    // From here on the policy of the project takes them, and the source that comes out compiles under the same one.
    for (level, part) in [(tdl::lower::Level::Declared, ":pixeldat (keep-observed)"), (tdl::lower::Level::Open, ":pixeldat (ref frag)")] {
        let i = ok(tdl::import::import_for(&s, "imported", "main", target(), level, &Default::default()));
        let g = ok(native_with(&i.source, level, &[], BTreeMap::new())).graph;
        assert!(g.nodes.len() == 4 && i.source.contains(part), "{}", i.source);
    }
}

#[test]
fn references_name_siblings_or_external_operators() {
    let r = set(set(object("r", "renderTOP"), "camera", json!(format!("{ROOT}/cam"))), "geometry", json!("geo1 geo2"));
    let r = set(set(r, "lights", json!("/project1/lamp")), "overridemat", json!("/project1/mats/phong1"));
    let s = host(vec![
        r,
        object("cam", "cameraCOMP"),
        set(object("n", "nullTOP"), "npasses", json!(1)),
        wired(object("over", "compositeTOP"), &[Some(("/project1/movie", 0)), Some(("r", 0))]),
        set(object("sel", "selectCHOP"), "chops", json!("../x")),
        set(object("cam2", "cameraCOMP"), "fogmap", json!("cam")),
    ]);
    let (i, _) = accept(&s);
    for part in [
        ":camera (ref cam)",
        ":overridemat (ref (external \"/project1/mats/phong1\" MAT))",
        ":inputs [(external \"/project1/movie\" TOP) r]",
        ":geometry (keep-observed)",
        ":lights (keep-observed)",
        ":chops (keep-observed)",
        ":fogmap (keep-observed)",
    ] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
    // A list is read operator by operator; nobody knows what these two are.
    reported(&i, "r.geometry: ", "declared type");
    reported(&i, "sel.chops: ", "relative path");
    reported(&i, "r.lights: ", "declared type");
    reported(&counted(&s), "n: ", "needs at least 1 wire");
}

#[test]
fn one_external_operator_has_one_type() {
    let s = host(vec![
        set(object("a", "midiinCHOP"), "device", json!("/x/y")),
        wired(object("b", "nullCHOP"), &[Some(("/x/y", 0))]),
        set(object("c", "constantCHOP"), "autoexportroot", json!("/x/y")),
    ]);
    let (i, _) = accept(&s);
    assert!(i.source.contains(":device (keep-observed)"), "{}", i.source);
    assert_eq!(i.source.matches("(external \"/x/y\" CHOP)").count(), 2, "{}", i.source);
}

#[test]
fn other_outputs_use_port() {
    let (i, _) = accept(&host(vec![object("n", "noiseCHOP"), wired(object("m", "mathCHOP"), &[Some(("n", 2)), Some(("n", 0))])]));
    assert!(i.source.contains(":inputs [(port n 2) n]"), "{}", i.source);
    let s = host(vec![object("c", "constantCHOP"), wired(object("m", "mathCHOP"), &[Some(("c", 1))])]);
    let i = counted(&s);
    assert!(!i.source.contains("mathCHOP"), "{}", i.source);
    reported(&i, "m: ", "output 1");
    // Where nobody counted the outputs, the wire of the network stays.
    assert!(accept(&s).0.source.contains(":inputs [(port c 1)]"));
}

fn feedback(extra: Vec<Object>) -> Vec<Object> {
    let mut v = vec![
        object("frame", "constantTOP"),
        set(wired(object("fb", "feedbackTOP"), &[Some(("frame", 0))]), "top", json!("mix")),
        wired(object("mix", "crossTOP"), &[Some(("frame", 0)), Some(("fb", 0))]),
        wired(object("out", "nullTOP"), &[Some(("mix", 0))]),
    ];
    v.extend(extra);
    v
}

#[test]
fn delayed_cycles_go_through_rec() {
    let (i, _) = accept(&host(feedback(vec![])));
    assert!(i.source.contains("cycle-1 (rec [[fb TOP] (td/feedbackTOP :id \"fb\" :inputs [frame] :top (ref mix))\n"), "{}", i.source);
    assert!(i.source.contains("mix (get cycle-1 :mix)") && i.source.contains("(outputs :out out)"), "{}", i.source);
    let start = || object("start", "constantTOP");
    let looped = |n: &str| set(wired(object(n, "feedbackTOP"), &[Some(("start", 0))]), "top", json!(n));
    let alone = host(vec![start(), looped("fb")]);
    assert!(accept(&alone).0.source.contains("(outputs :fb fb)"));
    // Many loops stay flat, so the reader depth does not limit the network size.
    let many = (0..300).map(|n| looped(&format!("f{n}"))).chain([start()]).collect();
    assert_eq!(accept(&host(many)).1.nodes.len(), 301);
    // Without the wire that gives the size TouchDesigner has an error there, and no program can say it.
    let i = counted(&host(vec![set(object("fb", "feedbackTOP"), "top", json!("fb"))]));
    assert!(!i.source.contains("feedbackTOP"), "{}", i.source);
    reported(&i, "fb: ", "needs at least 1 wire");
}

#[test]
fn cycles_without_a_delay_are_opened_or_left_out() {
    let s = host(vec![
        set(object("sel", "selectCHOP"), "chops", json!("wave")),
        set(object("wave", "noiseCHOP"), "autoexportroot", json!("sel")),
        set(object("self1", "noiseCHOP"), "autoexportroot", json!("self1")),
    ]);
    let (i, g) = accept(&s);
    assert_eq!(g.nodes.len(), 3);
    assert!(i.source.contains(":chops (ref wave)") && i.source.matches("(keep-observed)").count() == 2, "{}", i.source);
    reported(&i, "wave.autoexportroot: ", "closes a cycle");
    // Wires have no kept form, so the operators of a wire cycle stay outside.
    let ring = vec![
        wired(object("p", "mathCHOP"), &[Some(("q", 0))]),
        wired(object("q", "mathCHOP"), &[Some(("p", 0))]),
        wired(object("z", "nullCHOP"), &[Some(("q", 0))]),
    ];
    let (i, g) = accept(&host(ring.clone()));
    assert_eq!(g.nodes.len(), 1);
    assert!(i.source.contains("(external \"q\" td/mathCHOP)"), "{}", i.source);
    // A document claims every name, so readers of the ring cannot call it external.
    let mut s = host(ring);
    s.synthetic_identity = true;
    s.objects.iter_mut().for_each(|o| o.logical_id = Some(format!("main/{}", o.name)));
    let (i, g) = accept(&s);
    assert!(g.nodes.is_empty() && i.source.contains("(outputs :empty true)"));
    reported(&i, "z: ", "reads q, which stays in the overlay");
}

#[test]
fn a_loop_keeps_the_second_output_of_an_operator_in_it() {
    let s = host(vec![
        object("start", "constantTOP"),
        set(wired(object("fb", "feedbackTOP"), &[Some(("start", 0))]), "top", json!("mix")),
        wired(object("sw", "switchTOP"), &[Some(("fb", 0))]),
        wired(object("mix", "compositeTOP"), &[Some(("sw", 1))]),
    ]);
    let (i, g) = accept(&s);
    assert_eq!(g.nodes.len(), 4);
    assert!(i.source.contains(":top (ref mix)") && i.source.contains("(port sw 1)"), "{}", i.source);
}

#[test]
fn reserved_names_do_not_capture_forms() {
    let names = ["ref", "port", "let", "true", "none", "external", "rec", "get", "cycle", "td", "TOP", "outputs", "_"];
    let mut v: Vec<Object> = names.iter().map(|n| object(n, "noiseCHOP")).collect();
    v.push(set(set(object("id", "midiinCHOP"), "id", json!("7")), "channel", json!("1")));
    v.push(set(object("pars", "cycleCHOP"), "after", json!(0.123456789012)));
    let all: Vec<Option<(&str, u64)>> = names.iter().map(|n| Some((*n, 1))).collect();
    v.push(set(wired(object("m", "mathCHOP"), &all), "exporttable", json!("/a/b")));
    v.extend(feedback(vec![]));
    let (i, g) = accept(&host(v));
    assert_eq!(g.nodes.len(), names.len() + 7);
    for part in [":channel \"1\" :pars {:id \"7\"}", ":pars {:after pars.after}", "ref-op (td/noiseCHOP :id \"ref\")", "(port ref-op 1)"] {
        assert!(i.source.contains(part), "{part}\n{}", i.source);
    }
}

#[test]
fn every_input_that_leads_to_nothing_is_reported() {
    let mut s = parsed(&rich());
    let m = s.objects.iter_mut().find(|o| o.name == "math1").unwrap();
    m.inputs = vec![json!({"src": "ctl", "out": 3}), json!({"src": "ctl", "out": 4})];
    let (i, _) = accept(&s);
    reported(&i, "math1: ", "input 0 reads a connector of ctl");
    reported(&i, "math1: ", "input 1 reads a connector of ctl");
}

#[test]
fn unknown_and_opaque_data_stays_in_the_overlay() {
    let mut s = parsed(&rich());
    s.complete = false;
    let (_, g) = accept(&s);
    assert!(g.node("main/odd").is_none() && g.node("main/src").is_some() && g.node("main/ctl/@").is_some());
    let told = counted(&s);
    for (prefix, text) in [
        ("the snapshot is partial", ""),
        ("network data `annotations`", ""),
        ("odd: ", "not in the catalog"),
        // No Out operator stands behind this connector.
        ("math1: ", "reads a connector of ctl that has nothing behind it"),
        ("math2: ", "needs at least 1 wire"),
        ("null1: ", "reads math2, which stays in the overlay"),
        // The component itself is in the program, although nothing in it is.
        ("ctl/deep: ", "needs at least 1 wire"),
        ("ctl: `storage`", ""),
        ("ctl: `custom_pars`", ""),
        ("null1: `flags`", ""),
        ("table1: text content", ""),
        ("text1: text content", ""),
    ] {
        reported(&told, prefix, text);
    }
    s.build = "2024.1".into();
    reported(&ok(import(&s, "m", "main", target())), "the snapshot comes from build 2024.1", "");
    // Consumers of an unknown operator stay in the program and only read it.
    let s = parsed(&doc(
        json!([{"name": "odd", "type": "imaginaryCHOP"}, {"name": "n", "type": "nullCHOP", "inputs": ["odd"], "parameters": {"exporttable": "odd"}}]),
    ));
    let (i, g) = accept(&s);
    assert_eq!(g.nodes.len(), 1);
    assert!(i.source.contains(":inputs [(external \"odd\" CHOP)]"), "{}", i.source);
}

#[test]
fn several_external_writers_are_reported() {
    let osc = |n: &str| wired(object(n, "oscoutCHOP"), &[Some(("a", 0))]);
    let (i, _) = accept(&host(vec![object("a", "constantCHOP"), osc("x"), osc("y")]));
    assert!(i.source.contains(":resource \"x\"") && i.source.contains(":resource \"y\""));
    reported(&i, "several oscoutCHOP", "not confirmed");
}

#[test]
fn confirmed_foreign_identities_are_reported() {
    let mut s = host(vec![object("a", "constantCHOP")]);
    s.objects[0].logical_id = Some("other/deep/a".into());
    s.objects[0].owner = Some(owner_tag("p1"));
    let i = ok(import(&s, "m", "main", target()));
    reported(&i, "a: ", "other/deep/a is not expressed");
}

#[test]
fn invalid_requests_are_errors() {
    let s = host(vec![]);
    for (m, p) in [("a b", "main"), ("m", "a/b"), ("", "main"), ("m", "1x"), ("m", "let"), ("m) (x", "main"), ("m", "true")] {
        assert_eq!(code(import(&s, m, p, target())), "E103", "{m:?} {p:?}");
    }
    assert_eq!(code(import(&host(vec![object("a", "nullTOP"), object("a", "nullTOP")]), "m", "main", target())), "E701");
    assert!(accept(&s).0.report.iter().any(|l| l.contains("the program is empty")));
}

const CLASSES: [&str; 18] = [
    "baseCOMP",
    "geometryCOMP",
    "inCHOP",
    "outCHOP",
    "inTOP",
    "constantCHOP",
    "noiseCHOP",
    "mathCHOP",
    "nullCHOP",
    "feedbackTOP",
    "compositeTOP",
    "nullTOP",
    "switchTOP",
    "renderTOP",
    "cameraCOMP",
    "eventCHOP",
    "opexecuteDAT",
    "outTOP",
];
const NAMES: [&str; 9] = ["a", "b", "ref", "let", "n1", "true", "c_2", "port", "Z"];

/// A name as an operator in the network `home` may hold it, mostly one from there.
fn a_name(home: &'static str) -> impl Strategy<Value = String> {
    let near = prop::sample::select(&NAMES[..]).prop_map(move |n| if home.is_empty() { n.to_string() } else { format!("{home}/{n}") });
    let border = prop::sample::select(vec!["box/a", "box", "in", "box/in_a", "box/box"]).prop_map(String::from);
    prop_oneof![8 => near, 1 => border, 1 => Just("/project1/far".to_string()), 1 => Just(format!("{ROOT}/a")), 1 => Just("x y*".to_string())]
}

fn a_driver(kind: ParKind, home: &'static str) -> BoxedStrategy<Value> {
    let value = match kind {
        ParKind::Float => prop_oneof![
            (-4i32..4).prop_map(|x| json!(x as f64 / 4.0)),
            prop::num::f64::NORMAL.prop_map(|x| json!(x)),
            any::<i32>().prop_map(|x| json!(x))
        ]
        .boxed(),
        ParKind::Int => prop_oneof![any::<i64>().prop_map(|x| json!(x)), Just(json!(0.5))].boxed(),
        ParKind::Bool => prop_oneof![any::<bool>().prop_map(|x| json!(x)), (0..2).prop_map(|x| json!(x))].boxed(),
        ParKind::Ref(_) => a_name(home).prop_map(|x| json!(x)).boxed(),
        _ => prop_oneof![".*", "[=~]?[a-z*]{0,4}"].prop_map(|x| json!(x)).boxed(),
    };
    let code =
        prop_oneof![Just(json!({"mode": "expression", "expr": "me.time.frame"})), Just(json!({"mode": "bind", "expr": "op('a').par.x"}))];
    prop_oneof![8 => value.prop_map(|v| json!({"mode": "constant", "value": v})), 1 => code].boxed()
}

/// What a host may say about a component: controls in good order, some that no program makes, and text that is no list at all.
fn some_controls() -> impl Strategy<Value = Option<&'static str>> {
    prop::sample::select(vec![
        None,
        None,
        Some("[{\"default\":0.5,\"kind\":\"float\",\"label\":\"Speed\",\"max\":2.0,\"min\":0.0,\"name\":\"Speed\"}]"),
        Some(
            "[{\"default\":true,\"kind\":\"toggle\",\"label\":\"a\",\"name\":\"A\",\"page\":\"Look\"},{\"kind\":\"pulse\",\"label\":\"Ref\",\"name\":\"Ref\",\"page\":\"Look\"}]",
        ),
        Some("[{\"kind\":\"changed\",\"label\":\"Speed\",\"name\":\"Speed\"}]"),
        Some("nonsense"),
    ])
}

fn some_flags() -> impl Strategy<Value = BTreeMap<String, bool>> {
    let one = (prop::sample::select(vec!["bypass", "lock", "viewer", "render", "display", "allowCooking"]), any::<bool>());
    prop::collection::vec(one, 0..3).prop_map(|v| v.into_iter().map(|(k, b)| (k.to_string(), b)).collect())
}

fn an_object(home: &'static str, own: &'static str) -> impl Strategy<Value = Object> {
    let name = if home.is_empty() { own.to_string() } else { format!("{home}/{own}") };
    let params = move |class: &'static str| {
        let all = target().catalog.classes[class].params.iter().map(|(k, p)| (k.clone(), target().catalog.kind(p)));
        // References are rare among parameters but decide the shape of the program.
        let (refs, rest): (Vec<_>, Vec<_>) = all.partition(|p| matches!(p.1, ParKind::Ref(_)));
        let some = move |v: Vec<(String, ParKind)>, n: usize| {
            let n = n.min(v.len());
            prop::sample::subsequence(v, 0..=n).prop_flat_map(move |v| {
                v.into_iter().map(|(k, kind)| a_driver(kind, home).prop_map(move |d| (k.clone(), d))).collect::<Vec<_>>()
            })
        };
        (some(refs, 2), some(rest, 4)).prop_map(|(a, b)| a.into_iter().chain(b).collect::<BTreeMap<String, Value>>())
    };
    let wire = prop_oneof![1 => Just(None), 6 => (a_name(home), prop_oneof![5 => Just(0u64), 1 => 0u64..3]).prop_map(Some)];
    // The names of boxes belong to components.
    let class = match own {
        "box" | "in" => prop::sample::select(vec!["baseCOMP", "geometryCOMP", "containerCOMP", "constantCHOP"]).boxed(),
        _ => prop::sample::select(&CLASSES[..]).boxed(),
    };
    (class, prop::collection::vec(wire, 0..3), some_flags(), some_controls()).prop_flat_map(move |(class, wires, flags, controls)| {
        let name = name.clone();
        params(class).prop_map(move |mut p| {
            if let Some(c) = controls.filter(|_| class.ends_with("COMP")) {
                p.insert(tdl::graph::CONTROLS.into(), json!({"mode": "constant", "value": c}));
            }
            let w: Vec<Option<(&str, u64)>> = wires.iter().map(|w| w.as_ref().map(|(n, o)| (n.as_str(), *o))).collect();
            Object { params: p, flags: flags.clone(), ..wired(object(&name, class), &w) }
        })
    })
}

fn a_network() -> impl Strategy<Value = Vec<Object>> {
    let flat = prop::sample::subsequence(&NAMES[..], 0..=NAMES.len())
        .prop_flat_map(|names| names.into_iter().map(|n| an_object("", n)).collect::<Vec<_>>());
    let inside = |home: &'static str| {
        prop::sample::subsequence(&["a", "b", "n1", "in_a", "out_b"][..], 0..4)
            .prop_flat_map(move |names| names.into_iter().map(|n| an_object(home, n)).collect::<Vec<_>>())
    };
    // One time in two there are components, of which one stands in the other.
    let boxes = (an_object("", "box"), inside("box"), an_object("box", "in"), inside("box/in"))
        .prop_map(|(a, b, c, d)| [vec![a], b, vec![c], d].concat());
    (flat, prop_oneof![Just(vec![]), boxes]).prop_map(|(a, b)| [a, b].concat())
}

/// A host lists no place where a connector has the default one, and the compiler writes 0.
#[test]
fn a_connector_at_the_default_place_is_not_planned_again() {
    for wires in [vec![], vec![Some(("a", 0))]] {
        for reader in [false, true] {
            let mut all = vec![object("a", "constantTOP"), wired(object("box", "baseCOMP"), &wires), object("box/in_a", "inTOP")];
            if reader {
                all.push(wired(object("box/b", "nullTOP"), &[Some(("box/in_a", 0))]));
            }
            accept(&host(all));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn random_networks_import_without_changes(objects in a_network()) {
        let s = host(objects);
        accept(&s);
        // The same network as a document, when TDXN can state it.
        if let Ok(d) = tdxn::export(&s, "t", target()) {
            prop_assert_eq!(&ok(tdxn::parse(&tdxn::yaml(&d))), &d);
            let r = parsed(&d);
            prop_assert_eq!(meaning(&ok(tdxn::export(&r, "t", target()))), meaning(&d));
            accept(&r);
        }
    }

    #[test]
    fn arbitrary_text_never_panics(text in "[ -~\n]{0,60}") {
        if let Ok(v) = tdxn::parse(&text) {
            let _ = tdxn::read(&v, "main", target());
            let _ = tdxn::check(&v, target());
        }
    }
}
