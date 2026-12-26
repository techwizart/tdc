//! What stands in a parameter besides a constant, and what an operator holds: expressions, binds, controls, texts and tables. How a program says
//! it, which policy allows it, and that an import brings it back.
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::compiler::Native;
use tdl::diag::Res;
use tdl::graph::{Driver, Graph};
use tdl::import::import_for;
use tdl::lower::Level;
use tdl::snapshot::{Object, Snapshot};
use tdl::sync::Decisions;
use tdl::tdxn;

const LEVELS: [Level; 4] = [Level::Native, Level::References, Level::Declared, Level::Open];

fn at(body: &str, level: Level) -> Res<Native> {
    with_files(body, level, &[])
}

fn with_files(body: &str, level: Level, files: &[(&str, &str)]) -> Res<Native> {
    let assets: BTreeMap<String, String> = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let listed: Vec<&str> = files.iter().map(|f| f.0).collect();
    native_with(&format!("(module t)\n(defpatch main []\n  {body})"), level, &listed, assets)
}

fn open(body: &str) -> Graph {
    ok(at(body, Level::Open)).graph
}

/// Imports for a policy and compiles the source under the same one.
#[track_caller]
fn back(live: &Snapshot, level: Level) -> (String, Vec<String>, Graph) {
    let i = ok(import_for(live, "imported", "main", target(), level, &Default::default()));
    let g = ok(native_with(&i.source, level, &[], BTreeMap::new()).map_err(|mut d| {
        d.message += &format!("\n{}", i.source);
        d
    }));
    (i.source, i.report, g.graph)
}

/// The same network after an import, without an expression or a content left out.
#[track_caller]
fn whole(live: &Snapshot, g: &Graph) -> String {
    let (source, report, again) = back(live, Level::Open);
    assert_eq!(network(&again), network(g), "{source}\n{report:#?}");
    assert!(!source.contains("(keep-observed)"), "{source}\n{report:#?}");
    source
}

fn object(name: &str, class: &str, params: Value) -> Object {
    let params = params.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    Object { name: name.into(), class: class.into(), params, defaults_observed: true, ..Object::default() }
}

fn seen(objects: Vec<Object>) -> Snapshot {
    let mut s = Snapshot::empty(ROOT, "p1", "s1", "2025.33550");
    s.objects = objects;
    s
}

fn expression(e: &str) -> Value {
    json!({"mode": "expression", "expr": e})
}

const DRIVEN: &str = r#"(component [speed (slider 0.5 0.0 2.0) look (choice "add" ["add" "sub"]) tint (color 1.0 0.4 0.2) source (pick CHOP)]
  (let [clock (td/constantCHOP :id "clock" :const0value speed)
        leg (component :ry (channel clock 1) :class geometryCOMP [bend (slider 1 0 9) on (toggle true)]
              (let [knee (td/mathCHOP :id "knee" :inputs [clock] :gain (td-expr F32 :reads {:c (ref clock)} :body (* (channel :c "tx") (+ bend 2.5)))
                                      :postoff (td-expr F32 :body on))
                    foot (td/mathCHOP :id "foot" :inputs [knee] :gain (bind (param (ref knee) :gain)) :preoff (bind bend)
                                      :postoff (bind (param (ref clock) :const0value)))]
                {:foot foot}))
        after (td/mathCHOP :id "after" :inputs [(get leg :foot)] :gain (channel clock 0) :postoff (td-expr F32 :reads {:a (ref clock)} :body (- (abs (param :a :const0value))))
                           :preoff (td-expr F32 :body (max (get tint :g) (menu-index look))) :scope (td-expr Str :reads {:a (ref clock)} :body (param :a :const0name)))
        far (td/constantCHOP :id "far" :const0value (bind (param (ref (external "/project1/desk" COMP)) :Level)))
        pose (td/selectCHOP :id "pose" :chops source)]
    (outputs :a after :b far :c pose)))"#;

#[test]
fn expressions_binds_and_controls_come_back_in_their_typed_form() {
    let g = open(DRIVEN);
    let w = World::new(&g);
    let source = whole(&w.live, &g);
    for part in [
        ":const0value speed",
        // The operator at the border has this name, and the expression reads what stands before it.
        ":gain (td-expr F32 :reads {:in_clock (ref clock)} :body (* (channel :in_clock \"tx\") (+ bend 2.5)))",
        ":ry (td-expr F32 :reads {:clock (ref clock)} :body (channel :clock 1))",
        ":gain (bind (param (ref knee) :gain))",
        ":preoff (bind bend)",
        ":postoff (td-expr F32 :body on)",
        ":postoff (td-expr F32 :reads {:clock (ref clock)} :body (- (abs (param :clock :const0value))))",
        ":preoff (td-expr F32 :body (max (get tint :g) (menu-index look)))",
        ":scope (td-expr Str :reads {:clock (ref clock)} :body (param :clock :const0name))",
        ":const0value (bind (param (ref (external \"/project1/desk\" OP)) :Level))",
        ":chops source",
    ] {
        assert!(source.contains(part), "{part}\n{source}");
    }
    assert!(!source.contains("(opaque"), "{source}");
    // A stricter policy gets a source that it takes, and what is left out stays as it is.
    let (source, report, _) = back(&w.live, Level::Native);
    assert!(source.contains(":gain (keep-observed)") && report.iter().any(|l| l.contains("an expression is host code")), "{source}");
    let (source, ..) = back(&w.live, Level::References);
    assert!(source.contains("(bind bend)"), "{source}");
}

#[test]
fn drivers_that_nobody_can_read_stay_as_text_where_the_policy_is_open() {
    let odd = [
        ("gain", expression("op('a')[0]*2 + me.time.frame"), "(opaque :expression \"op('a')[0]*2 + me.time.frame\")"),
        ("postoff", json!({"mode": "bind", "expr": "ipar.Settings.Level"}), "(opaque :bind \"ipar.Settings.Level\")"),
        // Its own output within one frame has no typed form.
        ("preoff", expression("op('m')[0]"), "(opaque :expression \"op('m')[0]\")"),
    ];
    let params: serde_json::Map<String, Value> = odd.iter().map(|(k, v, _)| (k.to_string(), v.clone())).collect();
    let mut m = object("m", "mathCHOP", params.into());
    m.inputs = vec![json!({"src": "a", "out": 0})];
    let s = seen(vec![object("a", "constantCHOP", json!({})), m]);
    let (source, report, g) = back(&s, Level::Open);
    for (k, v, form) in &odd {
        assert!(source.contains(&format!(":{k} {form}")), "{form}\n{source}");
        assert!(report.iter().any(|l| l.starts_with(&format!("m.{k}: ")) && l.contains("nobody knows what it reads")), "{report:#?}");
        let want = if v["mode"] == "bind" { json!({"mode": "opaque", "raw": v}) } else { v.clone() };
        assert_eq!(named(&g, "m").params[*k].logical(), Some(want));
    }
    for level in &LEVELS[..3] {
        let (source, ..) = back(&s, *level);
        assert!(!source.contains("opaque") && source.matches("(keep-observed)").count() == 3, "{source}");
    }
    // An export belongs to the host, and nothing can write it.
    let s = seen(vec![object("e", "constantCHOP", json!({"const0value": {"mode": "export", "source": "zz", "channel": 0}}))]);
    assert!(back(&s, Level::Open).0.contains("(keep-observed)"));
}

#[test]
fn an_opaque_value_says_what_it_is_and_passes_every_check() {
    let one = |v: &str| format!(r#"(outputs :v (td/constantCHOP :id "c" :const0value {v}))"#);
    let good = one(r#"(opaque :expression "absTime.seconds % 2")"#);
    for level in &LEVELS[..3] {
        let d = at(&good, *level).err().expect("refused");
        assert!(d.code == "E610" && d.message.contains("nobody checked"), "{d}");
    }
    let n = ok(at(&good, Level::Open));
    // It is listed as a thing that nobody knows, and the strict mode refuses it.
    assert!(n.logical.certificate.unresolved.iter().any(|u| u.contains("opaque value of `const0value`")), "{:?}", n.logical.certificate);
    for (v, want) in [
        (r#"(opaque :expression "")"#, "E622"),
        (r#"(opaque :expression "a\nb")"#, "E622"),
        (r#"(opaque :expression "f(1")"#, "E622"),
        (r#"(opaque :expression "1 # x")"#, "E622"),
        (r#"(opaque :bind "=1")"#, "E622"),
        (r#"(opaque :constant "1")"#, "E211"),
        (r#"(opaque)"#, "E211"),
        (r#"(opaque :expression "1" :bind "2")"#, "E211"),
        (r#"(opaque :expression 1)"#, "E210"),
        // What the language can say has to be said that way, so that it follows the operator.
        (r#"(opaque :bind "op('x').par.gain")"#, "E210"),
        (r#"(opaque :bind "op('/project1/x').par.gain")"#, "E210"),
        (r#"(td-expr F32 :body (opaque :expression "1"))"#, "E610"),
    ] {
        assert_eq!(code(at(&one(v), Level::Open)), want, "{v}");
    }
    // A plan with it needs the open policy as well, whoever made it.
    let g = open(&one(r#"(opaque :bind "ipar.A.B")"#));
    let empty = Snapshot::empty(ROOT, "p1", "s1", "2025.33550");
    let none = Default::default();
    let r =
        |g: &Graph| tdl::plan::build(&tdl::plan::Request { graph: g, live: &empty, target: target(), deletes: &none, approvals: &none });
    assert!(r(&g).is_ok());
    assert_eq!(code(r(&Graph { policy: "declared".into(), ..g.clone() })), "E610");
    // A file of the host that a text makes TouchDesigner load needs its approval in every form.
    let p = ok(r(&open(r#"(outputs :v (td/baseCOMP :id "c" :externaltox (opaque :expression "me.name + '.tox'")))"#)));
    assert!(p.approvals_required.contains("load:main/c.externaltox#unchecked"), "{:?}", p.approvals_required);
}

#[test]
fn an_opaque_value_merges_like_any_other() {
    let one = |v: &str| {
        open(&format!(r#"(let [a (td/constantCHOP :id "a")] (outputs :v (td/mathCHOP :id "m" :inputs [a] :gain (opaque {v}))))"#))
    };
    for (old, new) in [(":expression \"op('a')[0] % 2\"", ":expression \"op('a')[0] % 3\""), (":bind \"ipar.A.B\"", ":bind \"ipar.A.C\"")] {
        let mut w = World::new(&one(old));
        let p = ok(w.sync(&one(new), &Decisions::new()));
        assert_eq!(p.operations.len(), 1, "{old}");
        // Changed on both sides it is a conflict with every choice.
        w.object("main/m").params.insert("gain".into(), json!({"mode": "constant", "value": 7.0}));
        let c = w.merge(&one(old), &Decisions::new()).conflicts;
        assert_eq!((c.len(), c[0].choices.len()), (1, 3), "{c:?}");
        assert!(w.merge(&one(new), &Decisions::new()).conflicts.is_empty(), "a manual value stays");
    }
    // An operator that a person renamed has its new name in the text as well.
    let mut w = World::new(&one(":expression \"op('a')[0] % 2\""));
    w.object("main/a").name = "b".into();
    let m = w.object("main/m");
    m.inputs[0]["src"] = json!("b");
    m.params.insert("gain".into(), expression("op('b')[0] % 2"));
    let m = w.merge(&one(":expression \"op('a')[0] % 2\""), &Decisions::new());
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let gain = &m.graph.node("main/m").unwrap().params["gain"];
    assert!(matches!(gain, Driver::Expression { expr, .. } if expr == "op('b')[0] % 2"), "{gain:?}");
}

#[test]
fn texts_and_tables_belong_to_the_program() {
    let body = r#"(let [note (td/textDAT :id "note" :content "first\n\tsecond\n")
        rows (td/tableDAT :id "rows" :content [["name" "value"] ["a b" ""]])
        made (td/tableDAT :id "made" :content (for [i (range 3) :key i] [(str i) (str (* i i))]))
        none (td/tableDAT :id "none" :content [])
        run (td/chopexecuteDAT :id "run" :content "def onOffToOn(channel, sampleIndex, val, prev):\n    return\n" :active false)
        look (td/glslTOP :id "look" :pixeldat (ref note))]
      (outputs :a note :b rows :c made :d none :e run :f look))"#;
    let g = open(body);
    let text = |n: &str| named(&g, n).content.as_ref().map(|c| c.text.clone());
    assert_eq!(text("rows").as_deref(), Some("name\tvalue\na b\t"));
    assert_eq!((text("made").as_deref(), text("none").as_deref()), (Some("0\t0\n1\t1\n2\t4"), Some("")));
    let mut w = World::new(&g);
    let (source, report, again) = back(&w.live, Level::Open);
    // Whoever imports the work of somebody else is told what may run.
    for part in ["run: the source holds its content", "run: chopexecuteDAT runs user code", "look: glslTOP runs user code"] {
        assert!(report.iter().any(|l| l.starts_with(part)), "{part}: {report:#?}");
    }
    // An empty text is what every new operator has.
    let mut want = network(&g);
    want.get_mut("none").unwrap().content = None;
    assert_eq!(network(&again), want, "{source}");
    assert!(source.contains(r#":content [["name" "value"] ["a b" ""]]"#), "{source}");
    // The program changes a cell; then somebody else changes another one.
    let next = open(&body.replace("\"a b\" \"\"", "\"a b\" \"1\""));
    assert_eq!(ok(w.sync(&next, &Decisions::new())).operations.len(), 1);
    w.object("main/rows").content = Some("name\tvalue\nc\t1".into());
    assert!(w.merge(&next, &Decisions::new()).conflicts.is_empty(), "a manual text stays");
    assert_eq!(w.merge(&g, &Decisions::new()).conflicts[0].field.as_deref(), Some("content"));
}

#[test]
fn content_may_be_code_so_the_policy_decides() {
    let inline = r#"(outputs :v (td/textDAT :id "t" :content "x"))"#;
    for level in &LEVELS[..3] {
        assert_eq!(code(at(inline, *level)), "E610");
    }
    let file = r#"(outputs :v (td/tableDAT :id "t" :content (asset "data/a.tsv")))"#;
    let files = [("data/a.tsv", "a\tb\r\n1\t2\r\n")];
    assert_eq!(code(with_files(file, Level::References, &files)), "E610");
    let n = ok(with_files(file, Level::Declared, &files));
    let c = named(&n.graph, "t").content.clone().unwrap();
    assert_eq!((c.text.as_str(), c.asset.as_deref()), ("a\tb\n1\t2", Some("data/a.tsv")));
    assert_eq!(code(with_files(file, Level::Declared, &[("data/a.tsv", "a\tb\n1\n")])), "E313");
    // A file that the manifest does not list.
    assert_eq!(code(native_with(&format!("(module t)\n(defpatch main []\n {file})"), Level::Declared, &[], BTreeMap::new())), "E610");
    for (form, want) in [
        (r#"(td/nullDAT :id "t" :inputs [(td/textDAT :id "s")] :content "x")"#, "E302"),
        (r#"(td/constantCHOP :id "t" :content "x")"#, "E302"),
        (r#"(td/textDAT :id "t" :content [["a"]])"#, "E210"),
        (r#"(td/tableDAT :id "t" :content "a")"#, "E210"),
        (r#"(td/tableDAT :id "t" :content [["a" "b"] ["c"]])"#, "E313"),
        (r#"(td/tableDAT :id "t" :content [["a\tb"]])"#, "E313"),
    ] {
        assert_eq!(code(at(&format!("(outputs :v {form})"), Level::Open)), want, "{form}");
    }
    // Parameters that select code: every level below the open one refuses them, as before.
    let callbacks = r#"(outputs :v (td/oscinDAT :id "o" :callbacks (ref (td/textDAT :id "t"))))"#;
    // An import says no more than its policy lets a program say.
    let body =
        r#"(outputs :v (td/oscinDAT :id "o" :callbacks (ref (td/textDAT :id "t" :content "import os"))) :e (td/executeDAT :id "e"))"#;
    let w = World::new(&open(body));
    for level in LEVELS {
        let (source, report, g) = back(&w.live, level);
        let is_open = level == Level::Open;
        assert_eq!((source.contains(":content \"import os\""), source.contains(":callbacks (ref t)")), (is_open, is_open), "{source}");
        assert_eq!(g.nodes.iter().any(|n| n.class == "executeDAT"), level >= Level::Declared, "{source}");
        assert!(is_open || report.iter().any(|l| l.starts_with("o.callbacks: ") && l.contains("selects code")), "{report:#?}");
    }
    assert_eq!(
        LEVELS.map(|l| at(callbacks, l).err().map(|d| d.code)),
        [Some("E610".into()), Some("E610".into()), Some("E610".into()), None]
    );
}

#[test]
fn a_document_holds_tables_and_the_component_above() {
    let g = open(
        r#"(let [up (td/nullCOMP :id "up") cam (td/cameraCOMP :id "cam" :under (ref up))
             box (component {:rows (td/tableDAT :id "rows" :content [["a" "b"] ["1" ""]])
                             :low (let [top (td/nullCOMP :id "top")] (td/geometryCOMP :id "low" :under (ref top)))})]
           (outputs :a cam :b (get box :rows) :c (get box :low)))"#,
    );
    let doc = ok(tdxn::export(&ok(tdxn::snapshot_of(&g)), "t", Some(target())));
    ok(tdxn::check(&doc, target()));
    let text = tdxn::yaml(&doc);
    let s = ok(tdxn::read(&ok(tdxn::parse(&text)), "main", target()));
    let have: BTreeMap<String, Object> =
        s.objects.into_iter().map(|o| (o.name.clone(), Object { logical_id: None, position: None, ..o })).collect();
    assert_eq!(have, network(&g), "{text}");
    // A cell that holds what separates cells cannot be read as text, so the document keeps it.
    let doc = |cell: &str| {
        let mut d = doc.clone();
        d["operators"] = json!([{"name": "t", "type": "tableDAT", "dat_content": [["a", cell]], "dat_content_format": "table"}]);
        ok(tdxn::read(&d, "main", target())).objects.remove(0)
    };
    assert_eq!((doc("b").content.as_deref(), doc("b").opaque.is_null()), (Some("a\tb"), true));
    let odd = doc("b\tc");
    assert_eq!((odd.content.as_deref(), &odd.opaque["tdxn"]["dat_content"]), (None, &json!([["a", "b\tc"]])));
}

#[test]
fn a_parameter_reads_any_channel_of_an_operator() {
    let body = |v: &str| {
        format!(r#"(let [a (td/patternCHOP :id "a" :channelname "tx ty") v {v}] (outputs :m (td/mathCHOP :id "m" :inputs [a] :gain v)))"#)
    };
    let gain = |v: &str, l: Level| at(&body(v), l).map(|n| named(&n.graph, "m").params["gain"].logical().unwrap());
    assert_eq!(ok(gain("(channel a 1)", Level::Open)), expression("op('a')[1]"));
    assert_eq!(ok(gain("(channel a \"ty\")", Level::References)), expression("op('a')['ty']"));
    // Without expressions only a number can say which one.
    assert_eq!(ok(gain("(channel a 1)", Level::Native)), json!({"mode": "export", "source": "main/a", "channel": 1}));
    assert_eq!(code(gain("(channel a \"ty\")", Level::Native)), "E610");
    // A wire always brings all channels, so nothing can calculate with one of them.
    for v in ["(+ (channel a 1) 1.0)", "(lag (channel a \"ty\") :attack (seconds 0.1) :release (seconds 0.1))"] {
        let n = ok(at(&body(v), Level::Open));
        assert!(n.graph.blockers[0].code == "E460" && n.graph.blockers[0].message.contains("another channel than the first"), "{v}");
    }
    let n = ok(at(r#"(outputs :v (channel (td/patternCHOP :id "a") 1))"#, Level::Open));
    assert_eq!(n.graph.blockers[0].code, "E460");
}

const PARTS: [&str; 26] = [
    "op('a')",
    "op('m')",
    "op('../x')",
    "op('/project1/far')",
    "parent()",
    "parent(2)",
    "me",
    ".par.gain",
    ".par.",
    ".par.Speed",
    "[0]",
    "['tx']",
    "(",
    ")",
    " + ",
    " * ",
    "-",
    "1.0",
    "2",
    "min(",
    ", ",
    ".width",
    "'",
    "\\",
    ";",
    "\n",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]
    /// Whatever stands in a parameter, the import makes a source that compiles to the same text, or leaves it alone.
    #[test]
    fn any_text_of_an_expression_survives(parts in prop::collection::vec(0..PARTS.len(), 1..9), bind in any::<bool>(), inside in any::<bool>()) {
        let text: String = parts.iter().map(|i| PARTS[*i]).collect();
        let v = json!({"mode": if bind { "bind" } else { "expression" }, "expr": text});
        let at = if inside { "box/" } else { "" };
        let mut m = object(&format!("{at}m"), "mathCHOP", json!({"gain": v}));
        m.inputs = vec![json!({"src": format!("{at}a"), "out": 0})];
        let mut all = vec![object(&format!("{at}a"), "constantCHOP", json!({})), m];
        if inside {
            all.insert(0, object("box", "baseCOMP", json!({})));
        }
        let s = seen(all);
        for level in LEVELS {
            let (source, _, g) = back(&s, level);
            let ids = s.ids();
            let want = &s.fields(s.object(&format!("{at}m")).unwrap(), &ids, target())["par.gain"];
            let have = network(&g).remove(&format!("{at}m")).and_then(|o| o.params.get("gain").cloned());
            // A typed bind to an operator of the network is printed with a relative name, which means the same.
            let same = |h: &Value| h["expr"] == text.as_str() || want["mode"] == "bind" && h["mode"] == "bind";
            prop_assert!(have.as_ref().is_none_or(same), "{text:?} {want} {have:?}\n{source}");
            prop_assert!(have.is_some() || source.contains(":gain (keep-observed)"), "{source}");
        }
    }
}

#[test]
fn an_import_never_hands_out_a_program_that_cannot_be_sent() {
    let scaled = expression("(op('a')[0] * 0.5)");
    let mut b = object("b", "transformTOP", json!({"tx": scaled}));
    b.inputs = vec![json!({"src": "c", "out": 0})];
    let far = object("far", "constantCHOP", json!({"const0value": scaled}));
    let s = seen(vec![object("a", "constantCHOP", json!({})), b, object("c", "noiseTOP", json!({})), far]);
    for level in &LEVELS[1..] {
        let (source, report, g) = back(&s, *level);
        assert!(g.blockers.is_empty(), "{level:?}\n{source}\n{:?}", g.blockers);
        let want = if *level == Level::Open { "(opaque :expression \"(op('a')[0] * 0.5)\")" } else { "(keep-observed)" };
        assert!(source.contains(&format!(":tx {want}")), "{level:?}\n{source}\n{report:#?}");
        // Another expression is not to blame.
        assert!(source.contains(":const0value (td-expr F32"), "{level:?}\n{source}");
        assert!(report.iter().any(|l| l.starts_with("b.tx: ")), "{report:#?}");
    }
}

#[test]
fn an_expression_that_goes_past_a_border_stays_as_text() {
    let g = open(DRIVEN);
    let mut w = World::new(&g);
    let knee = w.live.objects.iter_mut().find(|o| o.name == "leg/knee").unwrap();
    knee.params.insert("gain".into(), expression("op('../clock')[0]"));
    let (source, report, again) = back(&w.live, Level::Open);
    assert!(source.contains(":gain (opaque :expression \"op('../clock')[0]\")"), "{source}\n{report:#?}");
    assert!(report.iter().any(|l| l.starts_with("leg/knee.gain: ") && l.contains("nobody knows what it reads")), "{report:#?}");
    assert_eq!(named(&again, "leg/knee").params["gain"].logical(), Some(expression("op('../clock')[0]")));
    let (source, ..) = back(&w.live, Level::References);
    assert!(source.contains(":gain (keep-observed)"), "{source}");
}

#[test]
fn an_empty_text_is_said_where_a_new_operator_would_have_another_one() {
    let with = |name: &str, class: &str| Object { content: Some(String::new()), ..object(name, class, json!({})) };
    let s = seen(vec![with("e", "executeDAT"), with("p", "parameterexecuteDAT"), with("t", "textDAT"), with("b", "tableDAT")]);
    let (source, _, g) = back(&s, Level::Open);
    for (name, said) in [("e", true), ("p", true), ("t", false), ("b", false)] {
        assert_eq!(named(&g, name).content.as_ref().map(|c| c.text.as_str()), said.then_some(""), "{name}\n{source}");
    }
}

#[test]
fn a_source_that_the_compiler_refuses_says_so() {
    let cells = ["0123456789"; 2].join("\t");
    let big = vec![cells; 10_000].join("\n");
    let mut all =
        vec![object("a", "constantCHOP", json!({})), object("m", "constantCHOP", json!({"const0value": expression("(op('a')[0] * 0.5)")}))];
    all.extend((0..5).map(|i| Object { content: Some(big.clone()), ..object(&format!("t{i}"), "tableDAT", json!({})) }));
    let s = seen(all);
    let budget = tdl::expand::Budget::default();
    let i = ok(import_for(&s, "imported", "main", target(), Level::Open, &budget));
    assert!(i.report.iter().any(|l| l.contains("the compiler refuses this source") && l.contains("E121")), "{:#?}", i.report);
    // No expression is to blame for that.
    assert!(i.source.contains(":const0value (td-expr F32"));
    let i = ok(import_for(
        &s,
        "imported",
        "main",
        target(),
        Level::Open,
        &tdl::expand::Budget { nodes: 10_000_000, steps: 100_000_000, ..budget },
    ));
    assert!(!i.report.iter().any(|l| l.contains("refuses")), "{:#?}", i.report);
}

#[test]
fn a_content_that_nobody_could_read_is_not_unchanged() {
    let g = open(r#"(outputs :t (td/tableDAT :id "t" :content [["a"]]))"#);
    let mut w = World::new(&g);
    w.live.objects[0].content = None;
    w.live.objects[0].opaque = json!({"cells": "too many"});
    let c = w.merge(&open(r#"(outputs :t (td/tableDAT :id "t" :content [["b"]]))"#), &Decisions::new()).conflicts;
    assert_eq!((c[0].reason.as_str(), c[0].choices.len()), ("unreadable", 0));
    let (source, report, _) = back(&w.live, Level::Open);
    assert!(!source.contains(":content") && report.iter().any(|l| l.contains("neither in the source nor in the overlay")), "{report:#?}");
}

/// Text of the expression on a parameter, and what the graph knows that it reads.
fn expr<'a>(g: &'a Graph, name: &str, param: &str) -> (&'a str, Vec<&'a str>) {
    let d = &named(g, name).params[param];
    let Driver::Expression { expr, .. } = d else { panic!("{d:?}") };
    (expr, d.sources())
}

#[test]
fn python_text_keeps_every_letter_and_names_the_operators_that_it_declares() {
    let body = |v: &str| {
        format!(
            r#"(let [a (td/constantCHOP :id "a")
              c (component [speed (slider 0.5 0 1)] (let [m (td/mathCHOP :id "m" :inputs [a] :gain {v})] m))] (outputs :v c))"#
        )
    };
    let g = open(&body(
        r#"(opaque :expression "{'x': 1}['x'] + sin({src}['tx']) if {src}.numChans else {other}[0]" :reads {:src (ref a) :other (ref (external "/far" CHOP))})"#,
    ));
    let (text, reads) = expr(&g, "c/m", "gain");
    assert_eq!(text, "{'x': 1}['x'] + sin(op('../a')['tx']) if op('../a').numChans else op('/far')[0]");
    assert_eq!(reads, ["main/a", "external:/far"]);
    // Declared reads are known dependencies, so nothing is unresolved but the declaration itself, and a circle is found.
    let n = ok(at(&body(r#"(opaque :expression "{a}[0]" :reads {:a (ref a)})"#), Level::Open));
    assert!(n.logical.certificate.unresolved.iter().all(|u| !u.contains("opaque")), "{:?}", n.logical.certificate.unresolved);
    let circle = r#"(let [r (rec [[a CHOP] (td/constantCHOP :id "a" :const0value (opaque :expression "{b}[0]" :reads {:b (ref b)}))
      [b CHOP] (td/mathCHOP :id "b" :inputs [a])] b)] (outputs :v r))"#;
    assert_eq!(code(at(circle, Level::Open)), "E410");
    for (v, want) in [
        (r#"(opaque :expression "op('{a}')[0]" :reads {:a (ref a)})"#, "E622"),
        (r#"(opaque :bind "x.par.Y" :reads {:a (ref a)})"#, "E211"),
        (r#"(opaque :expression "1" :reads [(ref a)])"#, "E103"),
        (r#"(opaque :reads {:a (ref a)})"#, "E211"),
        (r#"(opaque :expression "1" :reads {:a 1.0})"#, "E210"),
    ] {
        assert_eq!(code(at(&body(v), Level::Open)), want, "{v}");
    }
    // Another name of the operator reaches what is declared, and only that.
    let g = open(
        r#"(let [a (td/constantCHOP :id "a" :named "b") m (td/mathCHOP :id "m" :inputs [a] :gain (opaque :expression "{a}[0] + op('z')[0]" :reads {:a (ref a)}))] (outputs :v m :a a))"#,
    );
    assert_eq!(expr(&g, "m", "gain").0, "op('b')[0] + op('z')[0]");
    // An event holds no expression.
    let d = at(r#"(outputs :v (td/timerCHOP :id "t" :start (opaque :expression "1")))"#, Level::Open).err().expect("refused");
    assert!(d.code == "E610" && format!("{d:?}").contains("tdl pulse"), "{d:?}");
}

#[test]
fn the_optimizer_leaves_alone_what_a_text_may_name() {
    let o1 = tdl::optimizer::Options { level: tdl::optimizer::OptLevel::O1, ..Default::default() };
    let build = |text: &str| {
        let t = format!(
            r#"(module t)
(defpatch main [[x (Signal F32)]]
  (let [half (* x 0.5) same (* x 0.5) m (td/mathCHOP :id "m" :inputs [(td/constantCHOP :id "k")] :gain half :preoff same :postoff (opaque :expression "{text}"))] (outputs :v m)))"#
        );
        ok(native_at(&t, Level::Open, &o1)).graph
    };
    let names = |g: &Graph| g.nodes.iter().filter(|n| ["half_mul", "same_mul"].contains(&n.name.as_str())).count();
    assert_eq!(names(&build("absTime.frame")), 1);
    assert_eq!(names(&build("op('same_mul')[0] + op('half_mul')[0]")), 2);
}

#[test]
fn an_export_is_an_operator_beside_its_target() {
    let body = |more: &str, v: &str| {
        format!(
            r#"(let [a (td/constantCHOP :id "a") c (component (let [m (td/mathCHOP :id "m" {more} :inputs [a] :gain {v})] m))] (outputs :v c))"#
        )
    };
    let export = "(export (channel a \"tx\"))";
    // It is no code, so every policy takes it.
    for level in LEVELS {
        let g = ok(at(&body("", export), level)).graph;
        assert_eq!(named(&g, "c/m").params["gain"], Driver::Export { source: "main/c/@/m/export/gain".into(), channel: 0 });
        let p = &named(&g, "c/m_export_gain").params;
        assert_eq!(
            (&p["renameto"], &p["channames"]),
            (&Driver::Constant { value: json!("m:gain") }, &Driver::Constant { value: json!("tx") })
        );
        assert_eq!(p["chops"], Driver::Reference { target: "main/c/@/in/a".into() });
    }
    // The channel follows the name of the target.
    let g = open(&body(":named \"other\"", export));
    assert_eq!(named(&g, "c/m_export_gain").params["renameto"], Driver::Constant { value: json!("other:gain") });
    for (v, want) in [("(export a)", "E210"), ("(export 1.0)", "E210"), ("(export (channel a 3))", "E460")] {
        let r = at(&body("", v), Level::Open).and_then(|n| n.graph.require_applicable());
        assert_eq!(code(r), want, "{v}");
    }
    let text = r#"(let [a (td/constantCHOP :id "a")] (outputs :v (td/textTOP :id "t" :text (export (channel a 0)))))"#;
    assert_eq!(code(at(text, Level::Open)), "E210");
    let circle = r#"(let [r (rec [[a CHOP] (td/constantCHOP :id "a" :const0value (export (channel b "x"))) [b CHOP] (td/mathCHOP :id "b" :inputs [a])] b)] (outputs :v r))"#;
    assert_eq!(code(at(circle, Level::Open)), "E410");
}

#[test]
fn a_number_keeps_the_digits_that_the_parameter_holds() {
    let value = |v: &str| {
        let n = ok(at(&format!(r#"(let [n 2.0] (outputs :v (td/constantCHOP :id "c" :const0value {v})))"#), Level::Open));
        let Driver::Constant { value } = named(&n.graph, "c").params["const0value"].clone() else { panic!() };
        (value, n.logical.warnings.iter().any(|w| w.code == "W212"))
    };
    for (v, want) in [
        ("16777217.0", 16777217.0),
        ("16777217", 16777217.0),
        ("-1700000000.123", -1700000000.123),
        ("(f64 16777217.0)", 16777217.0),
        ("0.1234567890123", 0.1234567890123),
        ("0.1", 0.1),
        ("2.2", 2.2),
    ] {
        assert_eq!(value(v), (json!(want), false), "{v}");
    }
    // A calculation has single precision and says so.
    assert_eq!(value("(* n 16777217.0)"), (json!(33554432.0), true));
}

#[test]
fn advice_says_what_to_write() {
    let told = |body: &str| format!("{:?}", at(body, Level::Open).err().expect("refused"));
    let d = told(r#"(let [a (td/nullTOP :id "a" :inputs [sky]) sky (td/noiseTOP :id "sky")] (outputs :o a))"#);
    assert!(d.contains("further down") && !d.contains("did you mean"), "{d}");
    let d = told(r#"(outputs :v (td/constantCHOP :id "x" :const0value (td-expr F32 :reads {} :body (sin 1.0))))"#);
    assert!(d.contains("(opaque :expression"), "{d}");
    // The way out that a missing calculation names works.
    let calculated = |v: &str| {
        let t = format!(
            "(module t)\n(defpatch main [[k (Signal F32)]] (let [x (* k 2.0)] (outputs :v (td/constantCHOP :id \"c\" :const0value {v}))))"
        );
        ok(native_with(&t, Level::Open, &[], BTreeMap::new())).graph
    };
    let g = calculated("(sqrt x)");
    assert!(format!("{:?}", g.blockers).contains("opaque :expression"), "{:?}", g.blockers);
    let g = calculated(r#"(opaque :expression "math.sqrt({x})" :reads {:x x})"#);
    assert!(g.blockers.is_empty() && expr(&g, "c", "const0value").0.starts_with("math.sqrt(op('"), "{g:?}");
}
