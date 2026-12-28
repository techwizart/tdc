//! The extractor over the files of an installation. What becomes of its output stands in `crates/tdc-schema/tests/imported.rs`.
use crate::common::*;
use serde_json::json;
use tdl::schema::{Catalog, ParKind};

const PAGE: &str = r#"<html><body><a href="x"><img src="PythonIcon.png"></a> <a>TryCHOP_Class</a>
<h2>Parameters</h2>
<div id="mode" style=""><span class="parNameCHOP">The <a href="y">Mode</a></span> <code>mode</code>&#160;- <span>+</span> - Chooses &lt;how&gt;.
<div class="mw-collapsible" id="mw-customcollapsible-mode">
<ul><li><span class="parNameCHOP">A &gt; B</span>&#160;<code>gt</code> - Is <a href="z">greater</a>.</li></ul>
<p><br></p>
<ul><li><span class="parNameCHOP">Off</span>&#160;<code>off</code> -</li></ul>
</div><p><i></i></p></div>
<div id="scope" style=""><span class="parNameCHOP">Scope</span> <code>scope</code> - Names.</div>
<div id="other"><code>another</code></div>
<span class="parNameCHOP">Input 0:</span> takes up to 3 inputs
</body></html>"#;

/// A tiny installation, whose files look like the real ones.
fn installation(dir: &std::path::Path) {
    let put = |p: &str, text: &str| {
        let p = dir.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("tdi/parTypes.py", "class ParMenu(Par[\"str\"]):\n\t\"x\"\nclass ParStrMenu(Par[\"str\"]):\n\t\"x\"\n");
    put("tdi/ops/chops/CHOP.py", "class CHOP(OP):\n\tend : float\n");
    put(
        "tdi/ops/chops/tryCHOP.py",
        "raise SystemExit('nobody runs this file')\nclass tryCHOP(CHOP):\n\tclass _Groups(X):\n\t\tmode : ParGroup\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n\t\tscope : ParGroup\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n\tclass _Pars(X):\n\t\tmode : ParMenu\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n\t\tscope : ParStrMenu\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n\tpar : _Pars\n\tparGroup : _Groups\n",
    );
    let help = json!({"help": {"CHOPs": {"tryCHOP": {"parameters": {"mode": {"label": "The Mode", "summary": "Chooses how.", "parType": "Menu"}}}}}});
    put("Config/TDParameterHelp.json", &help.to_string());
    put("https.docs.derivative.ca/Try_CHOP.htm", PAGE);
}

/// What the extractor makes of an installation.
fn extracted(d: &std::path::Path, out: &str) -> Vec<u8> {
    let (out, raw) = (d.join(out), d.join(out).join("raw.json"));
    let paths = [d, &out, &raw].map(|p| p.to_str().unwrap().to_string());
    let schemas = root().join("schemas");
    let args = ["--schemas", schemas.to_str().unwrap(), "schema", "generate", "--build", "2099.1", "--platform", "Test Bed"];
    let (code, said) = run_tdl(d, &[&args[..], &["--install", &paths[0], "--out", &paths[1], "--raw", &paths[2]]].concat());
    assert_eq!(code, 0, "{said}");
    std::fs::read(raw).unwrap()
}

#[test]
fn the_extractor_reads_files_and_gives_the_same_bytes_twice() {
    let d = tempfile::tempdir().unwrap();
    installation(d.path());
    let raw = extracted(d.path(), "one");
    assert_eq!(raw, extracted(d.path(), "two"));
    let (c, texts) = ok(Catalog::import_with_texts(&raw, false));
    assert_eq!(c.to_json(), ok(Catalog::import_with_texts(&raw, false).map(|x| x.0)).to_json());
    let k = &c.classes["tryCHOP"];
    assert_eq!((k.doc.as_deref(), &k.input_indices_hint[..], k.max_inputs_hint), (Some("Try_CHOP.htm"), &[0][..], Some(3)));
    let m = k.params["mode"].menu.as_ref().unwrap();
    assert_eq!((&m.values[..], m.labels["gt"].as_str()), (&["gt".to_string(), "off".into()][..], "A > B"));
    // Where the parameter help is silent, the page describes a parameter. A sign that opens a list is no text.
    for text in ["Is greater.", "The Mode", "Chooses how.", "Names."] {
        assert!(texts.to_json().contains(&format!("\"{text}\"")), "{text}: {}", texts.to_json());
    }
    assert!(k.params["scope"].menu.is_none() && k.params["scope"].page == "Main");
}

#[test]
fn a_type_without_a_definition_stays_what_the_files_write() {
    let d = tempfile::tempdir().unwrap();
    installation(d.path());
    let field = |name: &str, ty: &str| format!("\t\t{name} : {ty}\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n");
    let all = [("mode", "ParMenu"), ("edge", "ParEdge"), ("turn", "Par")];
    let (groups, pars) = (all.map(|x| field(x.0, "ParGroup")).concat(), all.map(|x| field(x.0, x.1)).concat());
    let text = format!("class tryCHOP(CHOP):\n\tclass _Groups(X):\n{groups}\tclass _Pars(X):\n{pars}\tpar : _Pars\n\tparGroup : _Groups\n");
    std::fs::write(d.path().join("tdi/ops/chops/tryCHOP.py"), text).unwrap();
    let c = ok(Catalog::import_with_texts(&extracted(d.path(), "out"), false).map(|x| x.0));
    // Neither gets a type from its name, and the name stays, so that an answer can define it later.
    for (name, ty) in [("edge", "ParEdge"), ("turn", "Par")] {
        let p = &c.classes["tryCHOP"].params[name];
        assert_eq!((p.ty.as_str(), &p.style, c.kind(p)), (ty, &None, ParKind::Unknown));
        assert!(!c.types.contains_key(ty));
    }
}
