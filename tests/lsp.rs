//! The language server, driven over standard input and output as an editor does it.
use crate::common;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

const PROGRAM: &str = r#"(module t)
; A bar that follows a level. It has a face.
(define-syntax bar
  (syntax-rules ()
    ((_ level gain)
     (component
       (let [size (td/mathCHOP :id "size" :inputs [level] :gain gain)
             face (td/nullCHOP :id "face" :inputs [size])]
         {:size size :face face})))))
(defpatch main []
  (let [level (td/constantCHOP :id "level" :const0value 0.5)
        a (bar level 2.0)
        image (td/constantTOP :id "image")
        out (td/nullCHOP :id "out" :inputs [(get a :face)])]
    (outputs :v out)))
"#;

struct Editor {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    next: u64,
    uri: String,
    messages: Vec<Value>,
}

impl Editor {
    fn open(text: &str, extra: &[(&str, &str)]) -> (Editor, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        for (n, t) in extra {
            let p = dir.path().join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        let file = dir.path().join("a b.tdl");
        std::fs::write(&file, text).unwrap();
        let mut child = common::tdl_command()
            .arg("lsp")
            .env("TDL_SCHEMAS", common::root().join("schemas"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let uri = format!("file://{}/a%20b.tdl", dir.path().canonicalize().unwrap().display());
        let mut e = Editor { child, to, from, next: 0, uri: uri.clone(), messages: vec![] };
        let r = e.ask(
            "initialize",
            json!({"capabilities": {"general": {"positionEncodings": ["utf-16", "utf-8"]}}, "initializationOptions": {"live": true}}),
        );
        assert_eq!(r["capabilities"]["positionEncoding"], "utf-8");
        e.tell("initialized", json!({}));
        e.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "tdl", "version": 1, "text": text}}));
        (e, dir)
    }

    fn send(&mut self, v: Value) {
        let s = v.to_string();
        write!(self.to, "Content-Length: {}\r\n\r\n{s}", s.len()).unwrap();
        self.to.flush().unwrap();
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn read(&mut self) -> Value {
        let mut n = 0;
        loop {
            let mut l = String::new();
            assert!(self.from.read_line(&mut l).unwrap() > 0, "the server ended");
            if l.trim().is_empty() {
                break;
            }
            n = l.trim().strip_prefix("Content-Length: ").unwrap().parse().unwrap();
        }
        let mut b = vec![0; n];
        self.from.read_exact(&mut b).unwrap();
        serde_json::from_slice(&b).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let m = self.read();
            if m["id"] == json!(id) {
                assert!(m["error"].is_null(), "{m}");
                return m["result"].clone();
            }
            self.messages.push(m);
        }
    }

    fn change(&mut self, text: &str) {
        let uri = self.uri.clone();
        self.tell("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": text}]}));
    }

    /// Messages about the file after the next pause in typing.
    fn problems(&mut self) -> Vec<Value> {
        loop {
            let m = self.read();
            if m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == json!(self.uri) {
                return m["params"]["diagnostics"].as_array().unwrap().clone();
            }
        }
    }

    /// Asks at the place marked with `|`, after sending the text without the mark.
    fn at(&mut self, method: &str, marked: &str) -> Value {
        let i = marked.find('|').expect("a mark");
        let text = marked.replacen('|', "", 1);
        self.change(&text);
        let line = text[..i].matches('\n').count();
        let col = i - text[..i].rfind('\n').map_or(0, |x| x + 1);
        let uri = self.uri.clone();
        self.ask(method, json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": col}}))
    }

    fn labels(&mut self, marked: &str) -> Vec<String> {
        let mut v: Vec<(String, String)> = self.at("textDocument/completion", marked)["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| (i["sortText"].as_str().unwrap().into(), i["label"].as_str().unwrap().into()))
            .collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn with(old: &str, new: &str) -> String {
    assert_eq!(PROGRAM.matches(old).count(), 1, "{old}");
    PROGRAM.replace(old, new)
}

#[test]
fn errors_come_and_go_while_typing() {
    let (mut e, _d) = Editor::open(PROGRAM, &[]);
    assert!(e.problems().iter().all(|d| d["severity"] != 1));
    e.change(&with(":const0value 0.5", ":const0valu 0.5"));
    let v = e.problems();
    let d = v.iter().find(|d| d["severity"] == 1).expect("an error");
    assert_eq!((d["code"].as_str(), d["range"]["start"]["line"].as_u64()), (Some("E302"), Some(10)));
    if !d["data"].is_null() {
        let uri = e.uri.clone();
        let a =
            e.ask("textDocument/codeAction", json!({"textDocument": {"uri": uri}, "range": d["range"], "context": {"diagnostics": [d]}}));
        assert_eq!(a[0]["edit"]["changes"][&uri][0]["newText"], ":const0value");
    }
    e.change(PROGRAM);
    assert!(e.problems().iter().all(|d| d["severity"] != 1));
    // An open form is reported and does not stop the server.
    e.change("(module t)\n(defpatch main []\n  (let [a (");
    assert_eq!(e.problems()[0]["code"], "E102");
}

#[test]
fn suggestions_know_the_place() {
    let (mut e, _d) = Editor::open(PROGRAM, &[]);
    let all = e.labels(&with("(bar level 2.0)", "(b|"));
    assert_eq!(all[0], "bar");
    assert!(all.iter().any(|x| x == "td/mathCHOP") && all.iter().any(|x| x == "component"));
    let p = e.labels(&with(":gain gain", ":|"));
    assert!(p.iter().any(|x| x == ":gain") && p.iter().any(|x| x == ":chopop"), "{p:?}");
    // Parameters that are there already are not offered again.
    assert!(!p.iter().any(|x| x == ":id" || x == ":inputs"), "{p:?}");
    let m = e.labels(&with(":gain gain", ":chopop |"));
    assert!(m.iter().any(|x| x == "\"add\""), "{m:?}");
    let m = e.labels(&with(":gain gain", ":chopop \"a|\""));
    assert!(m.iter().any(|x| x == "add") && !m.iter().any(|x| x.starts_with('"')), "{m:?}");
    // Fields of a record that a macro makes.
    assert_eq!(e.labels(&with("(get a :face)", "(get a :|)")), [":face", ":size"]);
    // Wires prefer the family of the operator, and later names are not visible.
    let w = e.labels(&with("[(get a :face)]", "[|]"));
    assert!(w.iter().position(|x| x == "level") < w.iter().position(|x| x == "image"), "{w:?}");
    assert!(!w.iter().any(|x| x == "out"));
    // Inside a macro its own names count.
    let g = e.labels(&with(":gain gain", ":gain |"));
    assert!(g.iter().any(|x| x == "gain") && g.iter().any(|x| x.starts_with("(td-expr")), "{g:?}");
    assert!(e.labels("(module t)\n|").iter().any(|x| x == "defpatch"));
    assert!(e.labels("(module t)\n(defn f [[x |]] F32 x)").iter().any(|x| x == "F32"));
    assert!(e.labels("; (|").is_empty() || !e.labels("; (|").iter().any(|x| x == "bar"));
}

#[test]
fn references_and_reserved_names_are_suggested() {
    let text = "(module t)\n(defpatch main []\n  (let [where (td/noiseCHOP :id \"where\")\n        tint (td/noiseTOP :id \"tint\")\n        skin (td/phongMAT :id \"skin\")\n        keys (td/midiinCHOP :id \"keys\" :pars {:id \"7\"})\n        dots (td/geometryCOMP :id \"dots\" :instanceop (ref where))]\n    (outputs :v where)))\n";
    let (mut e, _d) = Editor::open(text, &[]);
    let v = e.labels(&text.replace(":instanceop (ref where)", ":instanceop |"));
    assert!(v.iter().any(|x| x == "(ref where)") && v.iter().any(|x| x == "(ref tint)"), "{v:?}");
    assert!(!v.iter().any(|x| x == "(ref skin)"), "{v:?}");
    let v = e.labels(&text.replace(" :pars {:id \"7\"}", " :|"));
    assert!(v.iter().any(|x| x == ":pars {:id ...}") && !v.iter().any(|x| x == ":id"), "{v:?}");
    let v = e.labels(&text.replace("{:id \"7\"}", "{:|}"));
    assert!(v[0] == ":id" && v.iter().any(|x| x == ":channel"), "{v:?}");
    let h = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(h(&mut e, text.replace(":id \"keys\"", ":i|d \"keys\"")).contains(":pars {:id ...}"));
    let t = h(&mut e, text.replace(":instanceop", ":instance|op"));
    assert!(t.contains("(ref CHOP, DAT, POP, SOP or TOP)") && !t.contains("Note:"), "{t}");
}

#[test]
fn options_are_suggested_where_the_language_has_them() {
    let text = "(module t)\n(defn box [[x CHOP]] component\n  (component [on (toggle true) gain (slider 1.0 0.0 2.0 :clamp false) look (choice \"a\" [\"a\" \"b\"])] (td/nullCHOP :id \"n\" :inputs [x])))\n(defpatch main [[s (Signal F32)]]\n  (let [b (box (td/constantCHOP :id \"c\")) r (resample s :to :control :policy :hold) e (external \"x\" CHOP :reads :none)] (outputs :b b)))\n";
    let (mut e, _d) = Editor::open(text, &[]);
    let v = e.labels(&text.replace(":clamp false", ":|"));
    assert!(
        ["clamp", "label", "help", "line", "locked", "enable"].iter().all(|k| v.contains(&format!(":{k}")))
            && !v.contains(&":labels".into()),
        "{v:?}"
    );
    assert!(e.labels(&text.replace("[\"a\" \"b\"])", "[\"a\" \"b\"] :|)")).contains(&":labels".into()));
    assert_eq!(e.labels(&text.replace("[on (toggle", "[:| on (toggle")), [":header", ":page"]);
    // A value is no option, also if it is a keyword.
    assert_eq!(e.labels(&text.replace(":to :control", ":|")), [":policy", ":to"]);
    assert_eq!(e.labels(&text.replace(":reads :none", ":|")), [":reads"]);
    assert!(e.labels(&text.replace("]] component", "]] |")).contains(&"component".into()));
    // Nothing offers a form that is gone.
    assert!(!e.labels(&text.replace("(outputs :b b)", "(| )")).contains(&"extern".into()));
}

#[test]
fn components_offer_classes_and_their_parameters() {
    let text = "(module t)\n(defpatch main []\n  (let [skin (td/phongMAT :id \"skin\")\n        ball (component :class geometryCOMP :as self :material (ref skin) [size (slider 1.0 0.1 3.0)]\n               (td/sphereSOP :id \"shape\" :radx size))\n        view (td/renderTOP :id \"view\" :geometry (ref ball))]\n    (outputs :v view)))\n";
    let (mut e, _d) = Editor::open(text, &[]);
    let v = e.labels(&text.replace(":class geometryCOMP", ":class |"));
    assert!(v.iter().any(|x| x == "geometryCOMP") && v.iter().any(|x| x == "containerCOMP"), "{v:?}");
    assert!(!v.iter().any(|x| x == "fbxCOMP" || x == "td/sphereSOP" || x == "sphereSOP"), "{v:?}");
    let v = e.labels(&text.replace(" :as self", " :|"));
    assert!([":as", ":id", ":tx", ":instanceop"].iter().all(|k| v.iter().any(|x| x == k)), "{v:?}");
    assert!(![":class", ":material"].iter().any(|k| v.iter().any(|x| x == k)), "{v:?}");
    let v = e.labels(&text.replace(":material (ref skin)", ":material |"));
    assert_eq!(v[0], "(ref skin)");
    // The object that a Render TOP takes is the component; its controls and its own name are known in the body.
    let v = e.labels(&text.replace(":geometry (ref ball)", ":geometry |"));
    assert!(v.iter().any(|x| x == "(ref ball)"), "{v:?}");
    let v = e.labels(&text.replace(":radx size", ":radx |"));
    assert!(v.iter().any(|x| x == "size"), "{v:?}");
    let v = e.labels(&text.replace(":radx size", ":radx (td-expr F32 :reads {:me |})"));
    assert!(v.iter().any(|x| x == "self"), "{v:?}");
    let h = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    let t = h(&mut e, text.replace(":material", ":mat|erial"));
    assert!(t.contains("geometryCOMP"), "{t}");
    let t = h(&mut e, text.replace("(ref ball)", "(ref ba|ll)"));
    assert!(t.contains("In a component of the class `geometryCOMP`") && t.contains("Makes `td/sphereSOP`"), "{t}");
}

#[test]
fn flags_are_suggested_with_their_meaning() {
    let text = "(module t)\n(defpatch main []\n  (let [ball (component :class geometryCOMP :initial :empty\n               (td/sphereSOP :id \"shape\" :flags {:render true :display true}))]\n    (outputs :v ball)))\n";
    let (mut e, _d) = Editor::open(text, &[]);
    let v = e.labels(&text.replace(":display true}", ":|}"));
    assert!(v.iter().any(|x| x == ":display") && v.iter().any(|x| x == ":lock"), "{v:?}");
    assert!(!v.iter().any(|x| x == ":render" || x == ":allow-cooking" || x == ":rad"), "{v:?}");
    let v = e.labels(&text.replace(":display true}", ":display |}"));
    assert_eq!(v, ["false", "true"]);
    let v = e.labels(&text.replace(" :initial :empty", " :|"));
    assert!([":flags", ":initial"].iter().all(|k| v.iter().any(|x| x == k)), "{v:?}");
    let v = e.labels(&text.replace(":initial :empty", ":initial |"));
    assert_eq!(v, [":empty"]);
    let h = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(h(&mut e, text.replace(":render", ":ren|der")).contains("Render TOP"));
}

#[test]
fn lists_of_operators_are_suggested_item_by_item() {
    let text = "(module t)\n(defpatch main []\n  (let [cam (td/cameraCOMP :id \"cam\")\n        lamp (td/lightCOMP :id \"lamp\")\n        view (td/renderTOP :id \"view\" :camera [(ref cam)] :lights (ref lamp))]\n    (outputs :v view)))\n";
    let (mut e, _d) = Editor::open(text, &[]);
    let v = e.labels(&text.replace(":camera [(ref cam)]", ":camera [(ref cam) |]"));
    assert!(v.iter().any(|x| x == "(ref cam)") && !v.iter().any(|x| x == "(ref lamp)"), "{v:?}");
    let v = e.labels(&text.replace(":lights (ref lamp)", ":lights [|]"));
    assert!(v.iter().any(|x| x == "(ref lamp)") && !v.iter().any(|x| x == "(ref cam)"), "{v:?}");
    let h = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(h(&mut e, text.replace(":camera", ":cam|era")).contains("Takes several operators"));
}

#[test]
fn modules_are_suggested_and_followed() {
    let lib = "(module lib.shapes)\n; Twice a number.\n(defn twice [[x F32]] F32 (* x 2.0))\n";
    let text = "(module t)\n(use lib.shapes :as s)\n(defpatch main [] (let [a (td/constantCHOP :id \"a\" :const0value (s/twice 1.0))] (outputs :v a)))\n";
    let (mut e, d) = Editor::open(text, &[("lib/shapes.tdl", lib)]);
    assert!(e.problems().iter().all(|d| d["severity"] != 1));
    assert_eq!(e.labels(&text.replace("lib.shapes :as", "| :as")), ["a b", "lib.shapes", "tdl.forms", "tdl.panel", "tdl.workloads"]);
    assert!(e.labels(&text.replace("(s/twice 1.0)", "(s|")).iter().any(|x| x == "s/twice"));
    let r = e.at("textDocument/definition", &text.replace("s/twice", "s/tw|ice"));
    assert!(r["uri"].as_str().unwrap().ends_with("lib/shapes.tdl"), "{r}");
    assert_eq!(r["range"]["start"], json!({"line": 2, "character": 6}));
    let uri = format!("file://{}/lib/shapes.tdl", d.path().canonicalize().unwrap().display());
    // An unsaved change of a module counts for the file that uses it.
    e.tell(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "tdl", "version": 1, "text": lib.replace("twice", "double")}}),
    );
    e.change(text);
    assert_eq!(e.problems()[0]["code"], "E201");
}

#[test]
fn help_definitions_arguments_and_outline() {
    let (mut e, _d) = Editor::open(PROGRAM, &[]);
    let hover = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(hover(&mut e, with("(bar level 2.0)", "(b|ar level 2.0)")).contains("follows a level"));
    assert!(hover(&mut e, with("td/constantTOP", "td/cons|tantTOP")).contains("Constant TOP"));
    assert!(hover(&mut e, with(":const0value", ":const0|value")).contains("number"));
    assert!(hover(&mut e, with("(get a :face)", "(g|et a :face)")).contains("record"));
    let r = e.at("textDocument/definition", &with("(bar level 2.0)", "(bar le|vel 2.0)"));
    assert_eq!(r["range"]["start"], json!({"line": 10, "character": 8}));
    let s = e.at("textDocument/signatureHelp", &with("(bar level 2.0)", "(bar level |2.0)"));
    assert_eq!((s["signatures"][0]["label"].as_str(), s["activeParameter"].as_u64()), (Some("(bar level gain)"), Some(1)));
    let uri = e.uri.clone();
    e.change(PROGRAM);
    let o = e.ask("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}));
    let names: Vec<&str> = o[1]["children"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!((o[0]["name"].as_str(), names), (Some("bar"), vec!["level", "a", "image", "out"]));
}

#[test]
fn operators_under_the_cursor_have_their_network_names() {
    let (mut e, _d) = Editor::open(PROGRAM, &[]);
    e.problems();
    let mut under = |old: &str, new: &str| {
        let t = with(old, new);
        let i = t.find('|').unwrap();
        let (line, col) = (t[..i].matches('\n').count(), i - t[..i].rfind('\n').unwrap() - 1);
        let uri = e.uri.clone();
        e.ask("workspace/executeCommand", json!({"command": "tdl.operators", "arguments": [{"textDocument": {"uri": uri}, "position": {"line": line, "character": col}}]}))
    };
    assert_eq!(under("[level (td", "[le|vel (td"), json!(["level"]));
    assert_eq!(under(":const0value 0.5", ":const0value 0|.5"), json!(["level"]));
    assert_eq!(under("(bar level 2.0)", "(bar le|vel 2.0)"), json!(["level"]));
    assert_eq!(under("a (bar", "|a (bar"), json!(["a"]));
    assert_eq!(under("[size (td", "[si|ze (td"), json!(["a/size"]));
}

#[test]
fn positions_agree_in_both_encodings() {
    let (mut e, _d) = Editor::open("(module t)\n", &[]);
    let t = "(module t)\n(defpatch main [] (let [a (td/constantCHOP :id \"über 𝄞\" |)] (outputs :v a)))";
    assert!(e.labels(t).iter().any(|x| x == ":const0value"));
}

#[test]
fn a_text_with_a_menu_takes_any_names() {
    let text = |v: &str| {
        format!(
            "(module t)\n(defpatch main [] (let [a (td/constantCHOP :id \"a\") p (td/choptoPOP :id \"p\" :chop (ref a) :attrscope \"{v}\")] (outputs :v p)))\n"
        )
    };
    let (mut e, _d) = Editor::open(&text("P N"), &[]);
    assert_eq!(e.problems(), Vec::<Value>::new());
    // The menu of a text only suggests: every other name is one that the program or a person made.
    e.change(&text("P Q"));
    assert_eq!(e.problems(), Vec::<Value>::new());
}

#[test]
fn questions_are_shown_as_information() {
    let text = |v: &str| format!("(module t)\n(defpatch main [] (let [a (td/noiseTOP :id \"a\" {v} :resolutionw 64)] (outputs :v a)))\n");
    let (mut e, _d) = Editor::open(&text(""), &[]);
    let p = e.problems();
    assert!(p.len() == 1 && p[0]["code"] == "N330" && p[0]["severity"] == 3, "{p:?}");
    e.change(&text(":outputresolution \"half\""));
    let p = e.problems();
    assert!(p.len() == 1 && p[0]["code"] == "W321" && p[0]["severity"] == 2, "{p:?}");
    e.change(&text(":outputresolution \"custom\""));
    assert_eq!(e.problems(), Vec::<Value>::new());
}

#[test]
fn learned_operators_are_suggested() {
    let file = |build: &str| {
        json!({"format": "tdl.custom/2", "build": build, "classes": {"beatfinderCHOP": {"label": "Beat Finder", "family": "CHOP", "custom": true,
            "min_inputs": 1, "max_inputs": 1, "outputs": 1, "params": {"Method": {"type": "ParMenu", "label": "Method", "page": "Beat", "style": "Menu",
            "menu": ["energy", "flux"], "default": "energy"}}}}})
        .to_string()
    };
    let text = "(module t)\n(defpatch main [] (let [a (td/constantCHOP :id \"a\") b (td/beatfinderCHOP :id \"b\" :inputs [a] :Method \"flux\")] (outputs :v b)))\n";
    let (mut e, _d) = Editor::open(text, &[("custom-operators.json", &file("2025.33550"))]);
    assert_eq!(e.problems(), Vec::<Value>::new());
    assert!(e.labels(&text.replace("td/beatfinderCHOP", "beat|")).iter().any(|x| x == "td/beatfinderCHOP"));
    assert_eq!(e.labels(&text.replace("\"flux\"", "\"|\"")), ["energy", "flux"]);
    let h = e.at("textDocument/hover", &text.replace(":Method", ":Me|thod"));
    assert!(h["contents"]["value"].as_str().unwrap().contains("as TouchDesigner tells"), "{h}");
    // One input is needed, and two do not fit.
    e.change(&text.replace("[a]", "[a a]"));
    assert_eq!(e.problems()[0]["code"], "E320");
    let (mut e, _d) = Editor::open(text, &[("custom-operators.json", &file("2020.1"))]);
    let p = e.problems();
    assert!(p[0]["code"] == "E401" && p[0]["message"].as_str().unwrap().contains("learn"), "{p:?}");
}

#[test]
fn a_menu_without_names_and_a_fact_that_was_left_out_are_explained() {
    let project = "[project]\nid = \"6f0f7f6e-3b1f-4c55-9a53-5f1a3c1b7a12\"\nmain = \"a b.tdl\"\n[target.stage]\nroot = \"/project1/x\"\ncatalog = \"2025.33230-windows\"\n";
    let text = "(module t)\n(defpatch main []\n  (let [a (td/constantTOP :id \"a\")\n        b (td/addTOP :id \"b\" :inputs [a a] :chanmask \"16\")\n        i (td/infoDAT :id \"i\" :infotype \"general\")\n        l (td/lfoCHOP :id \"l\" :rate 60.0)]\n    (outputs :b b :i i :l l)))\n";
    let (mut e, _d) = Editor::open(text, &[("tdl.toml", project)]);
    // The editor, `schema inspect` and the compiler ask the same place, so they say the same about each of them.
    let said = json!(e.problems()).to_string();
    assert!(said.contains("the numbers 0 to 15"), "{said}");
    let h = |e: &mut Editor, t: String| e.at("textDocument/hover", &t)["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(h(&mut e, text.replace(":chanmask", ":chan|mask")).contains("a number from 0 to 15 as text"));
    assert!(h(&mut e, text.replace(":infotype", ":info|type")).contains("Menu: TouchDesigner told it, and it was left out"));
    assert!(h(&mut e, text.replace(":rate", ":ra|te")).contains("Default: differs from one operator to the next"));
    e.change(&text.replace("\"16\"", "\"rgb\""));
    let said = json!(e.problems()).to_string();
    assert!(said.contains("have numbers and no names"), "{said}");
}
