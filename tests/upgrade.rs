//! From one TouchDesigner build to the next: `tdl schema generate`, `diff`, `audit` and `tdl lock`, with made-up installations of builds that
//! nobody knows. The program is the real one and the same for all of them.
use crate::common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tdl::learned::Answers;
use tdl::registry::Registry;
use tdl::schema::Catalog;

/// A parameter of a made-up operator: name, type, label, description and menu items.
struct Par(&'static str, &'static str, &'static str, &'static str, &'static [(&'static str, &'static str, &'static str)]);

const VALUE: Par = Par("const0value", "ParFloat", "Value", "The value of the first channel. It may change over time.", &[]);
const GAIN: Par = Par("gain", "ParFloat", "Multiply", "Then multiply by this value.", &[]);
const POST: Par = Par("postoff", "ParFloat", "Post-Add", "At last add this value.", &[]);
const POSTOP: Par =
    Par("postop", "ParMenu", "Channel Post OP", "An operation at the end.", &[("off", "Off", ""), ("negate", "Negate", "Turns the sign.")]);

/// One build of a made-up product. `words` goes into every text, and into nothing else.
struct Build {
    number: &'static str,
    words: &'static str,
    math: Vec<Par>,
    more: &'static [&'static str],
}

impl Build {
    /// Writes the files as an installation has them.
    fn install(&self, dir: &Path) -> PathBuf {
        let at = dir.join(format!("Product.{}", self.number));
        let put = |p: &str, text: &[u8]| {
            let p = at.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put("bin/TouchDesigner.exe", b"MZ this is never started");
        put(
            "bin/lib/tdi/parTypes.py",
            b"raise SystemExit('nobody runs this file')\nclass ParFloat(Par['float']):\n\t'x'\nclass ParMenu(Par['str']):\n\t'x'\nclass ParSequence(Par['int']):\n\t'x'\n",
        );
        // A module of the installation with the name of a standard one must not come into play.
        put("bin/lib/json.py", b"raise SystemExit('the installation was executed')\n");
        let mut help = json!({});
        let math: Vec<&Par> = self.math.iter().collect();
        let mut all = vec![("constantCHOP", vec![&VALUE]), ("mathCHOP", math), ("nullCHOP", vec![])];
        all.extend(self.more.iter().map(|n| (*n, vec![&GAIN])));
        for (class, params) in all {
            let fields = |ty: Option<&str>| {
                params
                    .iter()
                    .map(|p| format!("\t\t{} : {}\n\t\t\"\"\"Parameter Page: Main\n\t\t\"\"\"\n", p.0, ty.unwrap_or(p.1)))
                    .collect::<String>()
            };
            let (groups, pars) = (fields(Some("ParGroup")), fields(None));
            let text = format!(
                "raise SystemExit('nobody runs this file')\nclass {class}(CHOP):\n\tclass _Groups(X):\n\t\tpass\n{groups}\tclass _Pars(X):\n\t\tpass\n{pars}\tpar : _Pars\n\tparGroup : _Groups\n"
            );
            put(&format!("bin/lib/tdi/ops/chops/{class}.py"), text.as_bytes());
            let mut told = json!({});
            let mut page = format!("<html><body><div><h2>Summary</h2><p>Page of {class}{}.</p></div>\n", self.words);
            for Par(name, ty, label, about, items) in &params {
                told[name] = json!({"label": label, "summary": format!("{about}{}", self.words), "parType": ty.trim_start_matches("Par")});
                page += &format!("<div id=\"{name}\"><span class=\"parNameCHOP\">{label}</span> <code>{name}</code> - {about}<ul>");
                for (n, l, a) in *items {
                    page += &format!("<li><span>{l}</span> <code>{n}</code> - {a}{}</li>", self.words);
                }
                page += "</ul></div>\n";
            }
            page += "<h2>Operator Inputs</h2><ul><li><span class=\"parNameCHOP\">Input 0:</span> - What comes in.</li></ul></body></html>";
            let label = class.trim_end_matches("CHOP");
            put(&format!("Samples/Help/https.docs.derivative.ca/{label}_CHOP.htm"), page.as_bytes());
            help[class] = json!({"label": label, "summary": format!("What the {label} CHOP does{}.", self.words), "parameters": told});
        }
        put("Config/TDParameterHelp.json", json!({"product": "x", "help": {"CHOPs": help}}).to_string().as_bytes());
        at
    }
}

fn old() -> Build {
    Build { number: "2098.10001", words: "", math: vec![GAIN, POST, POSTOP], more: &["goneCHOP"] }
}

fn new() -> Build {
    let postop = Par(POSTOP.0, POSTOP.1, POSTOP.2, POSTOP.3, &[("off", "Off", ""), ("minus", "Negate", "Turns the sign.")]);
    let post = Par("postoffset", POST.1, POST.2, POST.3, &[]);
    Build { number: "2099.10002", words: "", math: vec![GAIN, post, postop], more: &["freshCHOP"] }
}

const OLD: &str = "2098.10001-windows";
const NEW: &str = "2099.10002-windows";

struct Made {
    d: tempfile::TempDir,
}

impl Made {
    /// A project that has its own schema directory, made from the installations.
    fn new(builds: &[Build]) -> Made {
        let m = Made { d: tempfile::tempdir().unwrap() };
        std::fs::create_dir_all(m.project().join("src")).unwrap();
        for b in builds {
            let at = b.install(m.d.path());
            let r = m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"]);
            assert_eq!(r["ok"], true, "{r}");
        }
        m.program(":gain 2.0");
        m.manifest(None);
        m
    }

    fn project(&self) -> PathBuf {
        self.d.path().join("project")
    }

    fn program(&self, math: &str) {
        let text = format!(
            "(module m)\n(defpatch main []\n  (let [c (td/constantCHOP :id \"c\" :const0value 0.5)]\n    (outputs :v (td/mathCHOP :id \"m\" :inputs [c] {math}))))\n"
        );
        std::fs::write(self.project().join("src/main.tdl"), text).unwrap();
    }

    fn manifest(&self, catalog: Option<&str>) {
        let line = catalog.map_or(String::new(), |c| format!("catalog = {c:?}\n"));
        std::fs::write(self.project().join("tdl.toml"), format!("[project]\nid = \"p\"\n[target.stage]\nroot = \"/project1/p\"\n{line}"))
            .unwrap();
    }

    /// The program itself. Its own schemas are the only ones once they exist.
    fn run(&self, args: &[&str]) -> Value {
        let mut c = tdl_command();
        c.current_dir(self.project()).args(args);
        if self.project().join("schemas").is_dir() {
            c.env_remove("TDL_SCHEMAS");
        } else {
            c.env("TDL_SCHEMAS", root().join("schemas"));
        }
        let o = c.output().unwrap();
        serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }

    fn bytes(&self, file: &str) -> Vec<u8> {
        std::fs::read(self.project().join("schemas").join(file)).unwrap()
    }
}

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|x| format!("{} {}.{}", x["change"].as_str().unwrap(), x["class"].as_str().unwrap(), x["param"].as_str().unwrap_or("-")))
        .collect()
}

/// The schemas of a project with one accepted answer, the file of their catalog, and the answers.
fn answered() -> (Made, PathBuf, Answers) {
    let m = Made::new(&[old()]);
    let schemas = m.project().join("schemas");
    let file = schemas.join(format!("td-{OLD}.json"));
    let t = Registry::open(&schemas).unwrap().target(Some(OLD), None).unwrap();
    let mut a = Answers::new(&t.catalog, false);
    let gain = json!({"type": "ParFloat", "label": "Multiply", "page": "Main", "style": "Float", "default": 1.0});
    let told = json!({"label": "Math", "family": "CHOP", "custom": false, "min_inputs": 0, "max_inputs": 9, "outputs": 1, "params": {"gain": gain}});
    a.note(&ok(Registry::open(&schemas).unwrap().learning()), &t.catalog, "mathCHOP", serde_json::from_value(told).unwrap());
    let resolved = ok(a.resolve(t.catalog.clone()));
    ok(tdl::files::publish(&a.files(&file, &t.catalog, &resolved), true));
    (m, file, a)
}

/// New files of a build that somebody has answers about: the answers stay, on top of the new declarations.
#[test]
fn generating_again_keeps_the_answers() {
    let (m, file, a) = answered();
    let schemas = m.project().join("schemas");
    let at = Build { math: new().math, ..old() }.install(m.d.path());
    let generate = || m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"]);
    let r = generate();
    let (now, declared) = (ok(Catalog::load(&file)), ok(Catalog::load_declared(&file)));
    assert!(now == ok(a.resolve(declared.clone())) && ok(Answers::beside(&file)) == Some(a));
    assert_eq!(
        (&r["fingerprint"], r["written"].as_array().unwrap().len()),
        (&json!(now.fingerprint()), 4 + usize::from(schemas.join("adapters").is_dir()))
    );
    assert!(r["counts"] == now.counts() && now.counts() != declared.counts(), "the numbers are those of the catalog in use");
    let math = |c: &Catalog| c.classes["mathCHOP"].params["gain"].default.is_some();
    assert!(math(&now) && !math(&declared) && declared.classes["mathCHOP"].params.contains_key("postoffset"));
    let before = m.bytes(&format!("td-{OLD}.json"));
    generate();
    assert!(before == m.bytes(&format!("td-{OLD}.json")), "the same files give the same bytes");
    // The declarations are what this command makes, so it brings them back.
    std::fs::remove_file(Catalog::declared_place(&file)).unwrap();
    generate();
    assert!(before == m.bytes(&format!("td-{OLD}.json")) && ok(Catalog::load_declared(&file)) == declared);
}

/// Everything in a schema directory.
fn all_files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let entries = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    entries.flat_map(|p| if p.is_dir() { all_files(&p) } else { BTreeMap::from([(p.clone(), std::fs::read(&p).unwrap())]) }).collect()
}

#[test]
fn generating_never_drops_answers_and_changes_nothing_when_it_fails() {
    let (m, file, _) = answered();
    let schemas = m.project().join("schemas");
    let at = Build { math: new().math, ..old() }.install(m.d.path());
    let refused = |code: &str, text: &str| {
        let before = all_files(&schemas);
        let d = m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"])["diagnostics"][0].clone();
        assert!(d["code"] == code && d["message"].as_str().unwrap().contains(text) && d["fixes"].to_string().contains("--out DIR"), "{d}");
        assert!(all_files(&schemas) == before, "{text}");
    };
    // An adapter that cannot be written: the catalog waits for it.
    let rules = schemas.join(format!("adapters/{OLD}.json"));
    let text = std::fs::read(&rules).unwrap();
    std::fs::remove_file(&rules).unwrap();
    std::fs::create_dir(&rules).unwrap();
    refused("E801", "cannot write");
    std::fs::remove_dir(&rules).unwrap();
    std::fs::write(&rules, text).unwrap();
    // Without their file the answers would be lost, with the declarations and without.
    std::fs::remove_file(Answers::place(&file)).unwrap();
    refused("E401", ".learned.json");
    std::fs::remove_file(Catalog::declared_place(&file)).unwrap();
    refused("E401", ".learned.json");
    // Nobody can say what an unknown format holds.
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replacen("tdl.catalog/1", "tdl.catalog/0", 1)).unwrap();
    refused("E401", "tdl.catalog/0");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"])["ok"], true);
}

/// A new directory of which a write left only some files. The same command completes it.
#[test]
fn an_interrupted_generation_is_finished_by_the_same_command() {
    let m = Made { d: tempfile::tempdir().unwrap() };
    std::fs::create_dir_all(m.project()).unwrap();
    let at = old().install(m.d.path());
    let generate = || m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"]);
    let written: Vec<PathBuf> = serde_json::from_value(generate()["written"].clone()).unwrap();
    assert!(written.last().unwrap().ends_with(format!("td-{OLD}.json")), "{written:?}");
    let schemas = m.project().join("schemas");
    let whole = all_files(&schemas);
    // At the start, in the middle, and before the catalog, which is the last file.
    for stopped in [0, written.len() / 2, written.len() - 1] {
        written[stopped..].iter().for_each(|p| std::fs::remove_file(m.project().join(p)).unwrap());
        assert_eq!(generate()["ok"], true, "{stopped}");
        assert!(all_files(&schemas) == whole, "{stopped}");
    }
}

#[test]
fn an_unknown_build_needs_only_its_files() {
    let m = Made::new(&[old(), new()]);
    // Both builds stand side by side, each with its texts and with rules that are only assumed.
    let list = m.run(&["schema", "list"]);
    let keys: Vec<&str> = list["catalogs"].as_array().unwrap().iter().map(|c| c["key"].as_str().unwrap()).collect();
    assert_eq!(keys, [OLD, NEW]);
    m.manifest(Some(OLD));
    let before = m.run(&["check"]);
    assert_eq!((&before["ok"], &before["inputs"]["catalog"]), (&json!(true), &json!(OLD)), "{before}");
    assert!(before["unresolved"].to_string().contains("not for 2098.10001"), "{before}");
    m.run(&["lock"]);
    let graph = m.run(&["build", "--emit", "native"]);

    // What the new build means for this program is known before anything is changed.
    let d = m.run(&["schema", "diff", NEW]);
    assert_eq!((&d["diff"]["added_classes"], &d["diff"]["removed_classes"]), (&json!(["freshCHOP"]), &json!(["goneCHOP"])));
    assert_eq!((&d["program"]["network"], &d["program"]["touched"]), (&json!("the same"), &json!([])), "{}", d["program"]);
    assert_eq!(m.run(&["schema", "diff", OLD, NEW])["diff"], d["diff"]);
    let short = m.run(&["schema", "diff", NEW, "--brief"]);
    assert!(short["diff"].get("changes").is_none() && short["diff"]["counts"] == d["diff"]["counts"]);
    let a = m.run(&["schema", "audit", "--catalog", NEW]);
    assert_eq!((&a["key"], &a["reviewed_for_this_build"], a["gaps"].as_array().unwrap().len()), (&json!(NEW), &json!(false), 2));

    // The change is one line of tdl.toml and a new lock. The program stays as it is.
    m.manifest(Some(NEW));
    assert_eq!(m.run(&["check"])["diagnostics"][0]["code"], "E401");
    assert_eq!(m.run(&["lock"])["ok"], true);
    assert_eq!(m.run(&["check"])["inputs"]["catalog"], NEW);
    let after = m.run(&["build", "--emit", "native"]);
    assert_eq!((&after["nodes"], &after["build"]), (&graph["nodes"], &json!("2099.10002")));
}

#[test]
fn a_change_that_concerns_the_program_is_named() {
    let m = Made::new(&[old(), new()]);
    m.manifest(Some(OLD));
    m.program(":gain 2.0 :postop \"negate\"");
    let p = m.run(&["schema", "diff", NEW])["program"].clone();
    assert_eq!(names(&p["touched"]), ["menu mathCHOP.postop"]);
    assert_eq!(p["touched"][0]["no_longer_listed"], json!(["negate"]));
    assert_eq!((&p["new_diagnostics"][0]["code"], p["new_diagnostics"].as_array().unwrap().len()), (&json!("W311"), 1), "{p}");
    m.program(":postoff 1.0");
    let p = m.run(&["schema", "diff", OLD, NEW])["program"].clone();
    assert_eq!(names(&p["touched"]), ["removed mathCHOP.postoff"]);
    assert!(p["network"].as_str().unwrap().contains("does not compile") && p["new_diagnostics"][0]["code"] == "E302", "{p}");
    // A new name under the same label is most likely the same parameter.
    assert_eq!(p["touched"][0]["perhaps_now"], "postoffset", "{p}");
    // Somebody who writes the label is told the name and what the parameter does.
    m.program(":multiply 1.0");
    let r = m.run(&["check"]);
    let fix = &r["diagnostics"][0]["fixes"][0];
    assert_eq!(
        (&fix["replacement"], &fix["message"]),
        (&json!(":gain"), &json!("did you mean `:gain`? Multiply: Then multiply by this value."))
    );
}

#[test]
fn rules_that_do_not_hold_for_a_build_are_left_out_and_named() {
    let m = Made { d: tempfile::tempdir().unwrap() };
    std::fs::create_dir_all(m.project()).unwrap();
    let at = old().install(m.d.path());
    let r = m.run(&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "schemas"]);
    let gone = r["rules_left_out"].to_string();
    for what in ["lowering rule `lag` names unknown class", "the contract names unknown class", "input rule `TOP`"] {
        assert!(gone.contains(what), "{what}: {gone}");
    }
    assert!(!gone.contains("`scale`"), "{gone}");
    let notes = r["notes"].to_string();
    assert!(
        notes.contains("the name of the folder") && notes.contains("TouchDesigner.exe") && notes.contains("they are assumed"),
        "{notes}"
    );
    let rules: Value = serde_json::from_slice(&m.bytes(&format!("adapters/{OLD}.json"))).unwrap();
    assert_eq!((&rules["assumed"], rules["lowering"].get("lag")), (&json!(["2098.10001"]), None));
    assert!(rules["lowering"]["scale"].is_object() && rules["code"]["class_prefixes"].as_array().unwrap().len() > 1);
}

#[test]
fn the_same_files_give_the_same_bytes_wherever_they_lie() {
    let (a, b) = (Made::new(&[old(), new()]), Made::new(&[new(), old()]));
    for key in [OLD, NEW] {
        for f in [format!("td-{key}.json"), format!("td-{key}.help.json"), format!("adapters/{key}.json")] {
            assert!(a.bytes(&f) == b.bytes(&f), "{f}");
            assert!(!String::from_utf8(a.bytes(&f)).unwrap().contains(a.d.path().to_str().unwrap()));
        }
    }
    // Other words are another file of texts and nothing else: the lock stays valid.
    a.manifest(Some(OLD));
    a.run(&["lock"]);
    let other = Build { words: " in other words", ..old() }.install(b.d.path());
    let r = a.run(&["schema", "generate", "--install", other.to_str().unwrap()]);
    assert!(r["written"].to_string().contains("project/schemas/") && !r["notes"].to_string().contains("replaced"), "{r}");
    assert_eq!(a.bytes(&format!("td-{OLD}.json")), b.bytes(&format!("td-{OLD}.json")));
    assert_ne!(a.bytes(&format!("td-{OLD}.help.json")), b.bytes(&format!("td-{OLD}.help.json")));
    assert_eq!(a.run(&["check"])["ok"], true);
}

#[test]
fn a_folder_that_does_not_say_what_it_is_needs_an_option() {
    let m = Made { d: tempfile::tempdir().unwrap() };
    std::fs::create_dir_all(m.project()).unwrap();
    let at = m.d.path().join("copy");
    std::fs::rename(old().install(m.d.path()), &at).unwrap();
    std::fs::remove_file(at.join("bin/TouchDesigner.exe")).unwrap();
    let run = |more: &[&str]| m.run(&[&["schema", "generate", "--install", at.to_str().unwrap(), "--out", "made"], more].concat());
    let said = |v: Value| v["diagnostics"][0]["message"].as_str().unwrap().to_string();
    assert!(said(run(&[])).contains("does not say its build; add --build"));
    assert!(said(run(&["--build", "2098.10001"])).contains("does not say its platform; add --platform"));
    assert!(said(run(&["--build", "newest"])).contains("--build is a year and a number"));
    assert!(!m.project().join("made").exists());
    // The platform is that of the installation and not that of this computer.
    assert_eq!(run(&["--build", "2098.10001", "--platform", "macOS arm64"])["key"], "2098.10001-macos-arm64");
    // The program for Windows states its version, and an option that says something else is doubted.
    let version = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    std::fs::write(at.join("bin/TouchDesigner.exe"), version("..FileVersion\0\u{0}099.2098.10001\0")).unwrap();
    assert_eq!(run(&[])["target"], "2098.10001 Windows");
    assert!(run(&["--build", "2098.7"])["notes"].to_string().contains("but the folder says 2098.10001"));
    // The catalog itself says so for good, and the commands that describe catalogs repeat it.
    let made = |k: &str| serde_json::from_slice::<Value>(&std::fs::read(m.project().join(format!("made/td-{k}.json"))).unwrap()).unwrap();
    let label = made("2098.7-windows")["provenance"]["label"].as_str().unwrap().to_string();
    assert!(label.starts_with("\"2098.7 Windows\" is a label") && label.contains("build 2098.10001 (TouchDesigner.exe)"), "{label}");
    assert!(made("2098.10001-windows")["provenance"].get("label").is_none());
    let audit = m.run(&["schema", "audit", "--schemas", "made", "--catalog", "2098.7-windows"]);
    assert_eq!(audit["label"], json!(label));
    std::fs::remove_dir_all(at.join("Config")).unwrap();
    assert!(said(run(&[])).contains("lacks the parameter help (Config/TDParameterHelp.json)"));
}

#[test]
fn files_of_another_platform_are_doubted_if_a_catalog_has_the_same_declarations() {
    let m = Made::new(&[old()]);
    let at = m.d.path().join("copy");
    std::fs::rename(old().install(m.d.path()), &at).unwrap();
    // A copy without the program does not say its platform.
    std::fs::remove_file(at.join("bin/TouchDesigner.exe")).unwrap();
    let notes = |platform: &str| {
        let more = ["--build", "2098.7", "--platform", platform, "--out", "made"];
        m.run(&[&["schema", "generate", "--install", at.to_str().unwrap()], more.as_slice()].concat())["notes"].to_string()
    };
    assert!(notes("macOS arm64").contains("exactly the declarations of 2098.10001 Windows"));
    assert!(!notes("Windows").contains("exactly the declarations"));
}

#[test]
fn texts_are_shown_and_found_and_never_needed() {
    let m = Made::new(&[old()]);
    let raw = |args: &[&str]| run_tdl(&m.project(), args).1;
    let short = raw(&["schema", "show", "mathCHOP"]);
    assert!(
        short.contains("What the math CHOP does.") && short.contains("float  -- Multiply\n") && !short.contains("Then multiply"),
        "{short}"
    );
    assert!(short.contains("input 0: What comes in."), "{short}");
    let long = raw(&["schema", "show", "mathCHOP", "--all"]);
    assert!(long.contains("      Then multiply by this value.\n") && long.contains("      negate = Negate: Turns the sign.\n"), "{long}");
    let i = m.run(&["schema", "inspect", "mathCHOP", "postop"]);
    assert_eq!(i["help"], json!({"label": "Channel Post OP", "about": "An operation at the end.", "items": {"negate": "Turns the sign."}}));
    // Only the first sentence is kept unless somebody wants all.
    assert_eq!(m.run(&["schema", "inspect", "constantCHOP", "const0value"])["help"]["about"], "The value of the first channel.");
    let f = m.run(&["schema", "find", "multiply value"]);
    let hits: Vec<&str> = f["described_in_parameters"].as_array().unwrap().iter().map(|x| x["class"].as_str().unwrap()).collect();
    assert_eq!(hits, ["goneCHOP", "mathCHOP"], "{f}");
    assert_eq!(m.run(&["schema", "find", "does", "chop"])["described_as"].as_object().unwrap().len(), 4);
    let (_, out) = {
        let mut c = tdl_command();
        c.current_dir(m.project())
            .args(["repl", "--offline"])
            .env_remove("TDL_SCHEMAS")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), b":show mathCHOP\n:find multiply CHOP\n:show nixCHOP\n").unwrap();
        let o = child.wait_with_output().unwrap();
        (o.status.code(), String::from_utf8(o.stdout).unwrap())
    };
    let rows: Vec<Value> = out.lines().map_while(|l| serde_json::from_str(l).ok()).collect();
    assert!(
        rows[0]["result"]["text"].as_str().unwrap().contains("Multiply")
            && rows[1]["result"]["described_in_parameters"][0]["class"] == "goneCHOP",
        "{out}"
    );
    assert_eq!(rows[2]["ok"], false);

    // Without the file nothing is missing but the words, and the reader learns why.
    std::fs::remove_file(m.project().join(format!("schemas/td-{OLD}.help.json"))).unwrap();
    let bare = raw(&["schema", "show", "mathCHOP"]);
    assert!(bare.contains("  gain               float\n") && bare.contains("note: there are no descriptions"), "{bare}");
    assert_eq!(m.run(&["check"])["ok"], true);
    // A broken one stops no build either, because a build does not read it.
    std::fs::write(m.project().join(format!("schemas/td-{OLD}.help.json")), "{").unwrap();
    assert_eq!(m.run(&["check"])["ok"], true);
}

/// Answers of the language server about the places that `|` marks, each as JSON text.
fn ask_editor(m: &Made, asked: &[(&str, &str)]) -> Vec<String> {
    let uri = format!("file://{}/src/x.tdl", m.project().canonicalize().unwrap().display());
    let mut all = vec![json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"capabilities": {}}})];
    for (i, (method, marked)) in asked.iter().enumerate() {
        let at = marked.find('|').unwrap();
        all.push(json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "text": marked.replace('|', "")}}}));
        all.push(json!({"jsonrpc": "2.0", "id": i + 1, "method": method,
            "params": {"textDocument": {"uri": uri}, "position": {"line": 0, "character": at}}}));
    }
    all.push(json!({"jsonrpc": "2.0", "method": "exit"}));
    let mut c = tdl_command();
    c.current_dir(m.project())
        .arg("lsp")
        .env_remove("TDL_SCHEMAS")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut to = child.stdin.take().unwrap();
    for x in &all {
        let x = x.to_string();
        std::io::Write::write_all(&mut to, format!("Content-Length: {}\r\n\r\n{x}", x.len()).as_bytes()).unwrap();
    }
    drop(to);
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let bodies: Vec<Value> = out.split("Content-Length: ").filter_map(|b| serde_json::from_str(b.split_once("\r\n\r\n")?.1).ok()).collect();
    (1..=asked.len())
        .map(|i| bodies.iter().find(|b| b["id"] == i).unwrap_or_else(|| panic!("no answer {i} in {out}"))["result"].to_string())
        .collect()
}

#[test]
fn the_editor_shows_what_the_help_says() {
    let m = Made::new(&[old()]);
    let (hover, complete) = ("textDocument/hover", "textDocument/completion");
    let text = |inner: &str| format!("(module t) (defpatch main [] (outputs :v (td/{inner})))");
    let marked = [
        (hover, text("math|CHOP :gain 1.0")),
        (hover, text("mathCHOP :ga|in 1.0")),
        (hover, text("mathCHOP :post|op \"off\"")),
        (complete, text("mathCHOP :|")),
        (complete, text("mathCHOP :postop \"|\"")),
    ];
    let asked: Vec<(&str, &str)> = marked.iter().map(|(k, t)| (*k, t.as_str())).collect();
    let r = ask_editor(&m, &asked);
    assert!(r[0].contains("What the math CHOP does.") && r[0].contains("Input 0: What comes in."), "{}", r[0]);
    assert!(r[1].contains("(Multiply)") && r[1].contains("Then multiply by this value."), "{}", r[1]);
    assert!(r[2].contains("Negate: Turns the sign."), "{}", r[2]);
    assert!(r[3].contains("\"detail\":\"number, Multiply\""), "{}", r[3]);
    assert!(r[4].contains("\"detail\":\"Negate\"") && r[4].contains("Turns the sign."), "{}", r[4]);
}

#[test]
fn a_new_project_takes_its_own_copy() {
    let m = Made::new(&[old()]);
    let schemas = m.project().join("schemas");
    let r = m.run(&["new", "fresh", "http://127.0.0.1:9876/mcp", "--schemas", schemas.to_str().unwrap(), "--catalog", OLD]);
    assert_eq!(r["ok"], true, "{r}");
    let at = m.project().join("fresh");
    let toml = std::fs::read_to_string(at.join("tdl.toml")).unwrap();
    assert!(toml.contains(&format!("catalog = \"catalog/catalog-{OLD}.json\"\nadapters = \"catalog/adapters-{OLD}.json\"\n")), "{toml}");
    let (_, shown) = run_tdl(&at, &["--schemas", root().join("schemas").to_str().unwrap(), "schema", "show", "goneCHOP"]);
    assert!(shown.contains("float  -- Multiply"), "{shown}");
}

/// The whole workflow with a copy of a real installation, once under its own number and once as a build that nobody knows.
#[test]
#[ignore = "needs a copy of an installation: TD_BUNDLE, or bundles/windows/TD_2025.33550"]
fn a_real_installation_goes_the_same_way() {
    let bundle = std::env::var_os("TD_BUNDLE").map_or_else(|| root().join("bundles/windows/TD_2025.33550"), PathBuf::from);
    assert!(bundle.is_dir(), "{} is missing", bundle.display());
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("schemas");
    let (schemas, install) = (out.to_str().unwrap(), bundle.to_str().unwrap());
    let run = |args: &[&str]| {
        let (code, text) = run_tdl(workspace(), args);
        assert_eq!(code, 0, "{args:?}: {text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    run(&["schema", "generate", "--install", install, "--platform", "Windows", "--out", schemas]);
    let same = |f: &str| std::fs::read(out.join(f)).unwrap() == std::fs::read(root().join("schemas").join(f)).unwrap();
    assert!(same("td-2025.33550-windows.json"), "the catalog of the repository comes from the same files");
    let r = run(&["schema", "generate", "--install", install, "--build", "2099.1", "--platform", "Windows", "--out", schemas]);
    assert_eq!((&r["key"], &r["rules_left_out"]), (&json!("2099.1-windows"), &json!([])));
    assert!(r["notes"].to_string().contains("but the folder says 2025.33550"));
    let d = run(&["--schemas", schemas, "schema", "diff", "2025.33550-windows", "2099.1-windows"]);
    assert_eq!((&d["diff"]["changes"], &d["diff"]["target_changed"]), (&json!([]), &json!(true)));
    for (file, patch) in
        [("examples/offline/stage.tdl", "main"), ("examples/offline/cube.tdl", "main"), ("examples/offline/wall.tdl", "wall")]
    {
        let nodes = |key: &str| {
            run(&["--schemas", schemas, "build", file, "--patch", patch, "--emit", "native", "--catalog", key])["nodes"].clone()
        };
        assert_eq!(nodes("2025.33550-windows"), nodes("2099.1-windows"), "{file}");
    }
}
