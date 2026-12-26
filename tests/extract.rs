//! The extractor over the files of an installation. What becomes of its output stands in `crates/tdc-schema/tests/imported.rs`.
use crate::common::*;
use serde_json::json;
use tdl::schema::Catalog;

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

#[test]
fn the_extractor_reads_files_and_gives_the_same_bytes_twice() {
    let d = tempfile::tempdir().unwrap();
    installation(d.path());
    let run = |out: &str| {
        let (out, raw) = (d.path().join(out), d.path().join(out).join("raw.json"));
        let paths = [d.path(), &out, &raw].map(|p| p.to_str().unwrap().to_string());
        let schemas = root().join("schemas");
        let args = ["--schemas", schemas.to_str().unwrap(), "schema", "generate", "--build", "2099.1", "--platform", "Test Bed"];
        let (code, said) = run_tdl(d.path(), &[&args[..], &["--install", &paths[0], "--out", &paths[1], "--raw", &paths[2]]].concat());
        assert_eq!(code, 0, "{said}");
        std::fs::read(raw).unwrap()
    };
    let raw = run("one");
    assert_eq!(raw, run("two"));
    let (c, texts) = ok(Catalog::import_with_texts(&raw, false));
    assert_eq!(c.to_json(), ok(Catalog::import(&raw)).to_json());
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
