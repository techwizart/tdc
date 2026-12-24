//! Catalogs are data: one program, several platforms. Every command here runs the same compiled `tdl`.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use tdl::registry::Registry;
use tdl::schema::Target;

const WINDOWS: &str = "2025.33550-windows";
const MACOS: &str = "2025.33550-macos-arm64";

fn registry() -> Registry {
    Registry::open(&root().join("schemas")).unwrap()
}

fn load(key: &str) -> Target {
    registry().target(Some(key), None).unwrap()
}

fn tdl(dir: &Path, args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_tdl")).current_dir(dir).env_remove("TDL_SCHEMAS").args(args).output().unwrap();
    (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap())
}

fn json_of(dir: &Path, args: &[&str]) -> Value {
    let (code, out) = tdl(dir, args);
    assert_eq!(code, 0, "{args:?}: {out}");
    serde_json::from_str(&out).unwrap()
}

fn code_of(dir: &Path, args: &[&str]) -> String {
    let (code, out) = tdl(dir, args);
    assert_ne!(code, 0, "{args:?}: {out}");
    serde_json::from_str::<Value>(&out).unwrap()["diagnostics"][0]["code"].as_str().unwrap().to_string()
}

#[test]
fn both_catalogs_have_the_expected_counts() {
    let acceptance: Value = serde_json::from_str(&read("tests/fixtures/acceptance.json")).unwrap();
    let windows = acceptance.as_array().unwrap().iter().find(|e| e["id"] == "F01").unwrap()["expected"].clone();
    let macos: Value = serde_json::from_str(&read("tests/fixtures/catalog-macos-arm64.json")).unwrap();
    for (key, want) in [(WINDOWS, windows), (MACOS, macos)] {
        let got = load(key).catalog.counts();
        for (k, n) in want.as_object().unwrap() {
            assert_eq!(got[k], *n, "{key} {k}");
        }
    }
    assert_eq!(registry().default_key(), WINDOWS);
}

#[test]
fn the_platform_difference_is_exactly_known() {
    let d = tdl::schema::diff(&load(MACOS).catalog, &load(WINDOWS).catalog);
    assert_eq!((&d["added_classes"], &d["removed_classes"]), (&json!(["udtinDAT", "udtoutDAT"]), &json!([])));
    let got: BTreeSet<String> = d["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| format!("{} {}.{}", c["change"].as_str().unwrap(), c["class"].as_str().unwrap(), c["param"].as_str().unwrap()))
        .collect();
    let want = [
        "added bodytrackCHOP.maxbodies",
        "added bodytrackCHOP.peopletracking",
        "added bodytrackCHOP.probationage",
        "added bodytrackCHOP.shadowtrackingage",
        "style leapmotionCHOP.libfolder",
        "style leapmotionTOP.libfolder",
        "type leapmotionCHOP.libfolder",
        "type leapmotionTOP.libfolder",
    ];
    assert_eq!(got, want.map(String::from).into());
    assert_eq!(d["migration_required"], true);
}

#[test]
fn one_binary_builds_the_same_network_for_both_platforms() {
    for (file, patch) in [("examples/stage.tdl", "main"), ("examples/cube.tdl", "main"), ("examples/wall.tdl", "wall")] {
        let build = |key: &str| json_of(workspace(), &["build", file, "--patch", patch, "--emit", "native", "--catalog", key]);
        let (mut w, mut m) = (build(WINDOWS), build(MACOS));
        // A plan made for one platform is not valid for the other.
        assert_ne!(w["target"], m["target"], "{file}");
        for g in [&mut w, &mut m] {
            g.as_object_mut().unwrap().remove("target");
        }
        assert_eq!(w, m, "{file}");
    }
    let doc = |key: &str| tdl(workspace(), &["build", "examples/stage.tdl", "--emit", "tdxn", "--catalog", key]);
    assert_eq!(doc(WINDOWS), doc(MACOS));
}

#[test]
fn a_manifest_selects_the_platform_per_target() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("src")).unwrap();
    let manifest = format!(
        "[project]\nid = \"p\"\n[target.pc]\nroot = \"/a\"\ncatalog = {WINDOWS:?}\n[target.mac]\nroot = \"/a\"\ncatalog = {MACOS:?}\n"
    );
    std::fs::write(d.path().join("tdl.toml"), manifest).unwrap();
    std::fs::write(d.path().join("src/main.tdl"), "(module m)\n(defpatch main [] (outputs :v (td/udtinDAT :id \"u\")))\n").unwrap();
    let check = |t: &'static str| ["--target", t, "check"];
    let r = json_of(d.path(), &check("pc"));
    assert_eq!(r["inputs"]["catalog"], WINDOWS);
    // Declared does not mean available: nothing beyond the declaration is known.
    assert!(r["unresolved"].to_string().contains("udtinDAT"), "{r}");
    assert_eq!(code_of(d.path(), &check("mac")), "E301");
    let lock = json_of(d.path(), &["--target", "pc", "lock"]);
    assert_ne!(lock["lock"]["targets"]["pc"], lock["lock"]["targets"]["mac"]);
    // Another catalog under a locked target is noticed.
    assert_eq!(code_of(d.path(), &["--target", "pc", "--catalog", MACOS, "check"]), "E401");
}

/// A schema directory for an invented host, made by editing data only.
fn invented(dir: &Path) {
    let mut c: Value = serde_json::from_str(&read(&format!("schemas/td-{WINDOWS}.json"))).unwrap();
    (c["build"], c["platform"]) = (json!("2099.1"), json!("Test Bed"));
    let classes = c["classes"].as_object_mut().unwrap();
    let math = classes.remove("mathCHOP").unwrap();
    classes.insert("arithmeticCHOP".into(), math);
    let mut extra = classes["nullCHOP"].clone();
    extra["params"]["sparkle"] = extra["params"].as_object().unwrap().values().find(|p| p["type"] == "ParToggle").unwrap().clone();
    classes.insert("sparkleCHOP".into(), extra);
    let mut a: Value = serde_json::from_str(&read("schemas/adapters/stage-a.json").replace("\"mathCHOP\"", "\"arithmeticCHOP\"")).unwrap();
    a["builds"] = json!(["2099.1"]);
    a["name"] = json!("invented");
    std::fs::create_dir_all(dir.join("adapters")).unwrap();
    std::fs::write(dir.join("td-2099.1-test-bed.json"), c.to_string()).unwrap();
    std::fs::write(dir.join("adapters/invented.json"), a.to_string()).unwrap();
    std::fs::write(
        dir.join("default.json"),
        json!({"format": "tdl.schemas/1", "catalog": "2099.1-test-bed", "adapters": "invented"}).to_string(),
    )
    .unwrap();
}

#[test]
fn a_new_catalog_and_renamed_operators_need_no_new_compiler() {
    let d = tempfile::tempdir().unwrap();
    invented(d.path());
    let schemas = d.path().to_str().unwrap();
    let list = json_of(workspace(), &["--schemas", schemas, "schema", "list"]);
    assert_eq!((&list["catalogs"][0]["key"], &list["catalogs"][0]["default"]), (&json!("2099.1-test-bed"), &json!(true)));

    let g = json_of(workspace(), &["--schemas", schemas, "build", "examples/cube.tdl", "--emit", "native"]);
    let classes: Vec<&str> = g["nodes"].as_array().unwrap().iter().map(|n| n["class"].as_str().unwrap()).collect();
    assert!(classes.contains(&"arithmeticCHOP") && !classes.contains(&"mathCHOP"), "{classes:?}");
    assert_eq!(g["build"], "2099.1");

    // The reference model follows the renamed operator as well.
    let src = d.path().join("m.tdl");
    let program = |class: &str| {
        format!(
            "(module m)\n(defpatch main [] (outputs :v (td/{class} :id \"m\" :inputs [(td/constantCHOP :id \"c\" :const0value 0.25)] :gain 3.0)))\n"
        )
    };
    std::fs::write(&src, program("arithmeticCHOP")).unwrap();
    let sim = json_of(workspace(), &["--schemas", schemas, "sim", src.to_str().unwrap()]);
    assert_eq!(sim["frames"][0]["outputs"]["v"], 0.75);
    std::fs::write(&src, program("mathCHOP")).unwrap();
    assert_eq!(code_of(workspace(), &["--schemas", schemas, "check", src.to_str().unwrap()]), "E301");
    std::fs::write(&src, "(module m)\n(defpatch main [] (outputs :v (td/sparkleCHOP :id \"s\" :sparkle true)))\n").unwrap();
    json_of(workspace(), &["--schemas", schemas, "check", src.to_str().unwrap()]);
    assert_eq!(code_of(workspace(), &["check", src.to_str().unwrap()]), "E301", "the default catalog has no such operator");
}

#[test]
fn an_operation_without_a_rule_is_reported() {
    let d = tempfile::tempdir().unwrap();
    invented(d.path());
    let p = d.path().join("adapters/invented.json");
    let mut a: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    a["lowering"].as_object_mut().unwrap().remove("clamp");
    std::fs::write(&p, a.to_string()).unwrap();
    let r = json_of(workspace(), &["--schemas", d.path().to_str().unwrap(), "check", "examples/cube.tdl"]);
    assert_eq!(r["readiness"]["lowering"], "blocked");
    assert!(r["diagnostics"].to_string().contains("clamp") && r["diagnostics"].to_string().contains("E460"), "{r}");
}

#[test]
fn bad_schema_directories_are_refused() {
    let d = tempfile::tempdir().unwrap();
    invented(d.path());
    let p = d.path().join("adapters/invented.json");
    let good: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let r = Registry::open(d.path()).unwrap();
    r.target(None, None).unwrap();
    type Edit = fn(&mut Value);
    let edits: [(&str, Edit); 7] = [
        ("no code rules", |a| drop(a.as_object_mut().unwrap().remove("code"))),
        ("code rules that see nothing", |a| a["code"]["class_prefixes"] = json!([])),
        ("a driver outside the code rules", |a| a["foreign"]["glsl-pixel"]["classes"] = json!(["nullCHOP"])),
        ("an unknown operator", |a| a["lowering"]["clamp"]["class"] = json!("clampCHOP")),
        ("a missing operand", |a| drop(a["lowering"]["clamp"]["operands"].as_object_mut().unwrap().remove("low"))),
        ("an unknown operation", |a| a["lowering"]["levitate"] = a["lowering"]["text"].clone()),
        ("a model with an unknown parameter", |a| a["classes"]["lagCHOP"]["model"]["attack"] = json!("lagg")),
    ];
    for (what, edit) in edits {
        let mut a = good.clone();
        edit(&mut a);
        std::fs::write(&p, a.to_string()).unwrap();
        assert_eq!(r.target(None, None).err().unwrap_or_else(|| panic!("{what} was accepted")).code, "E401", "{what}");
    }
    let e = registry().catalog(Some("2025.33550-linux")).err().unwrap();
    assert!(e.code == "E401" && e.message.contains(WINDOWS) && e.message.contains(MACOS), "{}", e.message);
    assert_eq!(registry().catalog(Some("../x")).err().unwrap().code, "E401");
    // The content decides, not the file name.
    std::fs::copy(d.path().join("td-2099.1-test-bed.json"), d.path().join("td-2099.1-other.json")).unwrap();
    assert_eq!(r.catalog(Some("2099.1-other")).err().unwrap().code, "E401");
}

#[test]
fn a_host_on_another_platform_is_refused() {
    let g = graph(&read("examples/stage.tdl"));
    let live = |platform: Option<&str>| {
        let mut s = tdl::snapshot::Snapshot::empty(ROOT, "p1", "s1", "2025.33550");
        s.platform = platform.map(String::from);
        s
    };
    let plan = |s: &tdl::snapshot::Snapshot| {
        tdl::plan::build(&tdl::plan::Request {
            graph: &g,
            live: s,
            target: target(),
            deletes: &Default::default(),
            approvals: &Default::default(),
        })
    };
    ok(plan(&live(Some("Windows"))));
    assert_eq!(code(plan(&live(Some("macOS arm64")))), "E401");
    // A host that reports no platform is not refused for that reason alone.
    ok(plan(&live(None)));
    assert_ne!(live(Some("Windows")).revision(), live(Some("macOS arm64")).revision());
}

/// Rust may name operations and families. Operators, catalog sizes and platforms belong to the data.
#[test]
fn production_code_names_no_operator_count_or_platform() {
    let (w, m) = (load(WINDOWS).into_parts().0, load(MACOS).into_parts().0);
    let mut banned: BTreeSet<String> = w.classes.keys().chain(m.classes.keys()).cloned().collect();
    assert!(banned.len() > 600);
    for c in [&w, &m] {
        let n = c.counts();
        banned.extend(["classes", "fields", "ParMenuWithHint"].map(|k| n[k].to_string()));
        banned.insert(c.build.split('.').nth(1).unwrap().into());
    }
    banned.extend(["macos", "macOS", "arm64", "windows", "Windows"].map(String::from));
    let mut files = 0;
    let mut stack = vec![root().join("crates")];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            stack.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        if p.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        files += 1;
        let text = std::fs::read_to_string(&p).unwrap();
        let production = text.split("#[cfg(test)]").next().unwrap();
        for (i, line) in production.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")) {
            for word in line.split(|c: char| !c.is_ascii_alphanumeric()) {
                // `slice::windows` is a method, not a platform.
                if banned.contains(word) && !line.contains(&format!(".{word}(")) {
                    panic!("{}:{}: `{word}` belongs to the schema data", p.display(), i + 1);
                }
            }
        }
    }
    assert!(files > 30);
}
