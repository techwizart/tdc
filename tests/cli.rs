//! The installed binary: exit codes, output streams, files and scripted REPL sessions.
use crate::common;
use crate::common::{copy_dir, read, root, tdl_command, workspace};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

struct Run {
    code: i32,
    out: String,
    err: String,
}

impl Run {
    #[track_caller]
    fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|e| panic!("{e}\nstdout: {}\nstderr: {}", self.out, self.err))
    }
}

fn tdl_in(dir: &Path, args: &[&str], input: &str) -> Run {
    let mut c =
        tdl_command().args(args).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // The process may exit without reading its input.
    let _ = c.stdin.take().unwrap().write_all(input.as_bytes());
    let o = c.wait_with_output().unwrap();
    Run { code: o.status.code().unwrap(), out: String::from_utf8(o.stdout).unwrap(), err: String::from_utf8(o.stderr).unwrap() }
}

fn tdl(dir: &Path, args: &[&str]) -> Run {
    tdl_in(dir, args, "")
}

#[test]
fn schema_show_is_short_and_takes_several_classes() {
    let d = demo();
    let r = tdl(d.path(), &["schema", "show", "lagCHOP", "constantCHOP", "blurTOP"]);
    assert_eq!((r.code, r.err.as_str()), (0, ""));
    for want in [
        "lagCHOP  1 to 2 inputs (in TouchDesigner 2025.33230 Windows)\n",
        "  lag1 lag2          float  unit: lagunit",
        "numbered: const0..., const1..., as many as needed",
        // The numbers come from another build than the catalog, and the text says so.
        "blurTOP  1 input (in TouchDesigner 2025.33230 Windows)\n",
        "  + common (described with --all): autoexportroot ",
    ] {
        assert!(r.out.contains(want), "{want:?} is missing in\n{}", r.out);
    }
    assert!(!r.out.contains("  timeslice "));
    assert!(tdl(d.path(), &["schema", "show", "lagCHOP", "--all"]).out.contains("  timeslice          true/false"));
    // One wrong name does not hide the others.
    // What a program writes beside the parameters.
    let r = tdl(d.path(), &["schema", "show", "tableDAT", "executeDAT", "cameraCOMP", "nullTOP"]);
    let of = |n: &str| r.out.split("\n\n").find(|b| b.starts_with(n)).unwrap().to_string();
    assert!(of("tableDAT").contains("  :content           rows of cells"), "{}", r.out);
    assert!(of("executeDAT").contains("  :content           text\n") && !of("executeDAT").contains(":under"), "{}", r.out);
    assert!(of("cameraCOMP").contains("  :under             (ref ...)") && !of("cameraCOMP").contains(":content"), "{}", r.out);
    assert!(![":content", ":under"].iter().any(|w| of("nullTOP").contains(w)), "{}", r.out);
    let features = tdl(d.path(), &["schema", "audit"]).json()["features"].clone();
    for row in ["components: hierarchy", "operators: content", "operators: loops"] {
        assert!(features[row]["supported"].as_u64().unwrap() > 1, "{row}: {features}");
    }

    let r = tdl(d.path(), &["schema", "show", "noizeTOP", "nullTOP"]);
    assert_eq!(r.code, 0);
    assert!(r.out.contains("noizeTOP  is not in the catalog; did you mean noiseTOP?") && r.out.contains("\nnullTOP"), "{}", r.out);
    let r = tdl(d.path(), &["schema", "show", "noizeTOP"]);
    assert_eq!((r.code, r.json()["diagnostics"][0]["code"].as_str().unwrap().to_string()), (1, "E301".into()));
}

fn demo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    copy_dir(&root().join("examples/offline/project"), d.path());
    d
}

fn put(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn exit_codes_and_streams() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    put(dir, "good.tdl", &read("examples/offline/stage.tdl"));
    put(dir, "bad.tdl", &read("examples/offline/stage.tdl").replace(":gain", ":gian"));
    put(dir, "open.tdl", "(module m");
    let r = tdl(dir, &["check", "good.tdl"]);
    assert_eq!((r.code, r.json()["ok"].clone()), (0, json!(true)));
    assert!(r.err.is_empty(), "{}", r.err);
    let r = tdl(dir, &["check", "bad.tdl"]);
    let diag = r.json()["diagnostics"][0].clone();
    assert_eq!((r.code, diag["code"].as_str()), (1, Some("E302")));
    let (a, b) = (diag["primary"]["start"].as_u64().unwrap() as usize, diag["primary"]["end"].as_u64().unwrap() as usize);
    assert!(std::fs::read_to_string(dir.join("bad.tdl")).unwrap()[a..b].contains("gian"));
    assert_eq!(tdl(dir, &["check", "open.tdl"]).code, 1);
    assert_eq!(tdl(dir, &["check", "missing.tdl"]).code, 2);
    assert_eq!(tdl(dir, &["frobnicate"]).code, 2);
    assert_eq!(tdl(dir, &["--help"]).code, 0);
    // Text output keeps diagnostics on standard error.
    let r = tdl(dir, &["--format", "text", "check", "bad.tdl"]);
    assert!(r.code == 1 && r.err.contains("E302") && r.out.is_empty());
    let r = tdl(dir, &["explain", "E410"]);
    assert_eq!(r.json()["meaning"], "instantaneous cycle");
}

#[test]
fn a_project_approves_only_two_kinds_in_advance() {
    let dir = tempfile::tempdir().unwrap();
    let project = |kinds: &str| {
        let text =
            format!("[project]\nid = \"p\"\nmain = \"x.tdl\"\n[policy]\nauto_approve = {kinds}\n[target.stage]\nroot = \"/project1/t\"\n");
        put(dir.path(), "tdl.toml", &text);
        put(dir.path(), "x.tdl", "(module x)\n(defpatch main [] (outputs :v (td/constantCHOP :id \"k\")))");
        tdl(dir.path(), &["build"])
    };
    let plain = project("[]");
    assert_eq!(plain.code, 0, "{}", plain.out);
    // It says nothing about the network, so the build stays the same.
    assert_eq!(project("[\"delete\", \"state\"]").json(), plain.json());
    for wrong in ["load", "adopt", "reset", "optimizer", "create", "delete:main/k", "*", "Delete", ""] {
        let r = project(&format!("[\"delete\", {wrong:?}]"));
        let d = r.json()["diagnostics"][0].clone();
        let m = d["message"].as_str().unwrap();
        assert_eq!((r.code, d["code"].as_str()), (2, Some("E801")), "{wrong}: {d}");
        assert!(m.contains(&format!("takes only \"delete\" and \"state\", not {wrong:?}")) && m.contains("--approve"), "{m}");
    }
}

#[test]
fn explain_without_a_subject_lists_the_language() {
    // No project is needed.
    let dir = tempfile::tempdir().unwrap();
    let r = tdl(dir.path(), &["explain"]);
    let words = r.json()["words"].clone();
    assert_eq!(r.code, 0);
    let groups = [
        ("forms", "let"),
        ("functions", "direct"),
        ("component_options", ":initial"),
        ("controls", "slider"),
        ("in_td_expr", "menu-index"),
    ];
    for (group, word) in groups {
        assert!(words[group][word].as_str().is_some_and(|about| about.ends_with('.')), "{group} {word}");
        // One line for each word, and what the list names can be explained.
        assert_eq!(r.out.lines().filter(|l| l.trim_start().starts_with(&format!("\"{word}\": "))).count(), 1, "{word}");
        assert_eq!(tdl(dir.path(), &["explain", word]).code, 0, "{word}");
    }
    assert_eq!(words.as_object().unwrap().len(), groups.len());
}

#[test]
fn build_is_deterministic_and_layout_independent() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let src = read("examples/offline/stage.tdl");
    put(a.path(), "x.tdl", &src);
    put(b.path(), "deep/er/y.tdl", &format!("; other comment\r\n{}", src.replace('\n', "\r\n   ")));
    let one = tdl(a.path(), &["build", "x.tdl"]).json();
    let two = tdl(b.path(), &["build", "deep/er/y.tdl"]).json();
    assert_eq!(one["fingerprint"], two["fingerprint"]);
    let native = |d: &Path| std::fs::read(d.join(".tdl/build/stage/native.json")).unwrap();
    assert_eq!(native(a.path()), native(b.path()));
    let first = native(a.path());
    assert_eq!(tdl(a.path(), &["build", "x.tdl"]).json(), one);
    assert_eq!(first, native(a.path()));
}

#[test]
fn emitted_tdxn_matches_the_fixture() {
    let r = tdl(workspace(), &["build", "examples/offline/stage.tdl", "--target", "stage", "--emit", "tdxn-json"]);
    let want: Value = serde_json::from_str(&read("tests/fixtures/stage.json")).unwrap();
    assert_eq!(r.json(), want);
    let r = tdl(workspace(), &["build", "examples/offline/stage.tdl", "--emit", "tdxn"]);
    assert_eq!(serde_yaml_ng::from_str::<Value>(&r.out).unwrap(), want);
}

#[test]
fn plan_against_a_document_is_the_fixture_edit() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "after.tdl", &read("examples/offline/stage.tdl").replace(":gain 2.0", ":gain 3.0"));
    let doc = root().join("examples/offline/stage.tdxn");
    let r = tdl(d.path(), &["plan", "after.tdl", "--against", doc.to_str().unwrap(), "--out", "c.json", "--embody"]).json();
    let want: Value = serde_json::from_str(&read("tests/fixtures/gain.plan.json")).unwrap();
    assert_eq!(r["operations"], want["operations"]);
    assert_eq!(r["embody_calls_preview"][0], serde_json::from_str::<Value>(&read("tests/fixtures/gain.mcp.json")).unwrap());
    // A document never carries live identity, and this directory has no host.
    let rev = r["base_revision"].as_str().unwrap();
    assert_eq!(tdl(d.path(), &["apply", "c.json", "--expect-revision", rev]).code, 2);
}

#[test]
fn explain_works_in_both_directions() {
    let r = tdl(workspace(), &["explain", "main/scale1", "--field", "gain", "--file", "examples/offline/stage.tdl"]).json();
    assert_eq!(r["origins"][0]["source"][0]["text"], "2.0");
    assert_eq!(r["origins"][0]["inverse"], "unique_literal");
    let s = &r["origins"][0]["source"][0];
    let at = format!("examples/offline/stage.tdl:{}:{}", s["line"], s["column"]);
    let back = tdl(workspace(), &["explain", "--at", &at, "--file", "examples/offline/stage.tdl"]).json();
    assert!(
        back["physical"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["physical"] == "main/scale1" && p["field"].as_str().unwrap_or("").ends_with("gain"))
    );
    let r = tdl(workspace(), &["explain", "main/h/mul", "--field", "gain", "--file", "examples/offline/cube.tdl"]).json();
    assert_eq!(r["origins"][0]["source"][0]["text"], "2.2");
    assert_eq!(tdl(workspace(), &["explain", "main/nothing", "--file", "examples/offline/stage.tdl"]).code, 1);
}

#[test]
fn schema_commands() {
    let r = tdl(workspace(), &["schema", "inspect", "mathCHOP", "gain", "--json"]).json();
    assert_eq!((r["kind"].as_str(), r["about"]["capability"].as_str()), (Some("Float"), Some("modeled_semantics")));
    // An unknown default is a word, a known one a fact with its evidence.
    assert_eq!((r["default"].clone(), r["declared"].get("default")), (json!("unknown"), None));
    let r = tdl(workspace(), &["schema", "inspect", "audiooscillatorCHOP", "octave"]).json();
    assert_eq!((&r["default"]["value"], &r["default"]["evidence"]), (&json!(1.0), &json!("Hint")));
    assert!(tdl(workspace(), &["schema", "show", "audiooscillatorCHOP"]).out.contains("  octave             float  default 1.0"));
    let r = tdl(workspace(), &["schema", "inspect", "mathCHOPS"]);
    assert!(r.code == 1 && r.out.contains("mathCHOP?"));
    let counts = tdl(workspace(), &["schema", "counts"]).json();
    assert_eq!(counts["counts"]["fields"], 20704);
    assert_eq!((&counts["coverage"]["parameters"], &counts["coverage"]["gaps"]), (&json!(20704), &json!([])));
    let cat = "schemas/td-2025.33550-windows.json";
    assert_eq!(tdl(workspace(), &["schema", "diff", cat, cat]).json()["diff"]["changes"], json!([]));
}

#[test]
fn a_changed_catalog_is_caught_by_the_lock() {
    let d = demo();
    assert_eq!(tdl(d.path(), &["lock"]).code, 0);
    assert_eq!(tdl(d.path(), &["check"]).code, 0);
    let mut c: Value = serde_json::from_str(&read("schemas/td-2025.33550-windows.json")).unwrap();
    c["classes"]["mathCHOP"]["params"].as_object_mut().unwrap().remove("integer");
    put(d.path(), "other.json", &c.to_string());
    let r = tdl(d.path(), &["--catalog", "other.json", "check"]);
    assert_eq!((r.code, r.json()["diagnostics"][0]["code"].clone()), (4, json!("E401")));
    // The message says how to go on, and that way works.
    assert!(r.out.contains("run `tdl lock`") && r.out.contains("`tdl plan` shows"), "{}", r.out);
    assert_eq!(tdl(d.path(), &["--catalog", "other.json", "check"]).code, 4);
    let text = std::fs::read_to_string(d.path().join("tdl.toml"))
        .unwrap()
        .replace("[target.stage]\n", "[target.stage]\ncatalog = \"other.json\"\n");
    put(d.path(), "tdl.toml", &text);
    assert_eq!((tdl(d.path(), &["check"]).code, tdl(d.path(), &["lock"]).code, tdl(d.path(), &["check"]).code), (4, 0, 0));
}

#[test]
fn corrections_reach_every_command() {
    let d = demo();
    let old = tempfile::tempdir().unwrap();
    for f in ["default.json", "td-2025.33550-windows.json", "adapters/stage-a.json"] {
        put(old.path(), f, &read(&format!("schemas/{f}")));
    }
    let schemas = old.path().to_str().unwrap();
    let text = "(module main)\n(defpatch main []\n  (let [where (td/noiseCHOP :id \"where\")\n        dots (td/geometryCOMP :id \"dots\" :instanceop (ref where))]\n    (outputs :dots dots)))\n";
    put(d.path(), "src/main.tdl", text);
    assert_eq!(tdl(d.path(), &["--schemas", schemas, "check"]).json()["diagnostics"][0]["code"], "E210");
    let r = tdl(d.path(), &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let r = tdl(d.path(), &["schema", "conflicts"]).json();
    let raw: Value = serde_json::from_str(&common::read("schemas/td-2025.33550-windows.json")).unwrap();
    let params = raw["classes"].as_object().unwrap().values().flat_map(|k| k["params"].as_object().unwrap().values());
    let recorded: usize = params.filter_map(|p| p["conflicts"].as_array()).map(Vec::len).sum();
    assert_eq!((r["ok"].clone(), r["discrepancies"].clone()), (json!(true), json!(recorded)));
    assert!(r["references"].as_array().unwrap().iter().any(|g| g["parameters"].to_string().contains("geometryCOMP.instanceop")));
    let r = tdl(d.path(), &["schema", "inspect", "geometryCOMP", "instanceop"]).json();
    assert_eq!(
        (&r["takes"]["declared"], &r["takes"]["evidence"], &r["declared"]["type"]),
        (&json!("SOP"), &json!("inferred"), &json!("ParSOP"))
    );
    let r = tdl(d.path(), &["schema", "show", "geometryCOMP"]);
    assert!(r.out.contains("(ref CHOP, DAT, POP, SOP or TOP)"), "{}", r.out);
}

#[test]
fn the_lock_pins_every_fact_that_decides_what_is_accepted() {
    let d = demo();
    let own = tempfile::tempdir().unwrap();
    for f in ["default.json", "td-2025.33550-windows.json", "adapters/stage-a.json", "contracts.json"] {
        put(own.path(), f, &read(&format!("schemas/{f}")));
    }
    let run = |args: &[&str]| tdl(d.path(), &[&["--schemas", own.path().to_str().unwrap()], args].concat());
    let edit = |file: &str, f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&read(&format!("schemas/{file}"))).unwrap();
        f(&mut v);
        put(own.path(), file, &v.to_string());
    };
    let reset = |file: &str| put(own.path(), file, &read(&format!("schemas/{file}")));
    assert!(run(&["schema", "audit"]).json()["lock"].as_str().unwrap().contains("there is no tdl.lock"));
    assert_eq!(run(&["lock"]).code, 0);
    assert!(run(&["schema", "audit"]).json()["lock"].as_str().unwrap().contains("pins catalog, adapters and contracts"));
    // Better words, better evidence and what an audit found are no other fact, wherever they stand.
    edit("contracts.json", &|v| v["references"][0]["source"] = json!("said in another way"));
    edit("adapters/stage-a.json", &|v| (v["live_status"], v["classes"]["mathCHOP"]["evidence"]) = (json!("tried"), json!("seen")));
    edit("td-2025.33550-windows.json", &|v| {
        v["provenance"]["help"] = json!("other pages");
        let k = &mut v["classes"]["mathCHOP"];
        (k["doc"], k["params"]["gain"]["label"]) = (json!("Other.htm"), json!("Gain"));
        k["params"]["gain"]["conflicts"] = json!(["declared style A, parameter help says B"]);
        k["params"]["gain"]["default"] = json!({"value": 1.0, "evidence": "Observed", "source": "x"});
    });
    assert_eq!(run(&["check"]).code, 0);
    ["contracts.json", "adapters/stage-a.json", "td-2025.33550-windows.json"].iter().for_each(|f| reset(f));
    // One of each kind. `schema::rules_change_a_digest_and_their_explanations_do_not` tries the others.
    type Edit = fn(&mut Value);
    let edits: [(&str, &str, Edit); 2] = [
        ("contracts.json", "tdl.lock: contracts.", |v| v["references"][0]["accepts"] = json!(["TOP"])),
        ("td-2025.33550-windows.json", "the catalog or the adapters differ", |v| {
            v["classes"]["mathCHOP"]["inputs"]["value"] = json!([3, 3])
        }),
    ];
    for (file, what, f) in edits {
        edit(file, &f);
        let r = run(&["check"]);
        let said = r.json()["diagnostics"][0].clone();
        assert_eq!((r.code, &said["code"]), (4, &json!("E401")), "{file}");
        assert!(said["message"].as_str().unwrap().contains(what), "{said}");
        assert!(said["fixes"].to_string().contains("`tdl lock`"), "{said}");
        reset(file);
    }
    assert_eq!(run(&["check"]).code, 0);
    // A lock that does not pin all of it is refused, and `tdl lock` writes a whole one.
    let lock = std::fs::read_to_string(d.path().join("tdl.lock")).unwrap();
    put(d.path(), "tdl.lock", lock.split("[facts").next().unwrap());
    let said = run(&["check"]).json()["diagnostics"][0].clone();
    assert!(said["code"] == "E401" && said["fixes"][0]["message"].as_str().unwrap().contains("run `tdl lock`"), "{said}");
    // One target without its facts, whichever it is, and facts without their target.
    let (head, tail) = lock.split_at(lock.find("[facts").unwrap());
    let name = head.split("[targets]\n").nth(1).unwrap().split(' ').next().unwrap().to_string();
    let other = head.replace("[targets]\n", "[targets]\nzz = \"0\"\n");
    let lonely = head.replace(&format!("{name} = "), "zz = ");
    for (text, who) in [(format!("{head}[facts]\n"), name.as_str()), (format!("{other}{tail}"), "zz"), (format!("{lonely}{tail}"), "zz")] {
        put(d.path(), "tdl.lock", &text);
        for command in [&["check"][..], &["schema", "audit"]] {
            let r = run(command);
            assert!(
                r.code == 4 && r.out.contains("E401") && r.out.contains("incomplete") && r.out.contains(&format!("`{who}`")),
                "{}",
                r.out
            );
            assert!(r.out.contains("run `tdl lock`") && !r.out.contains("pins catalog"), "{}", r.out);
        }
    }
    // Facts of this target that are there but say nothing are not taken for proof.
    put(d.path(), "tdl.lock", &format!("{head}[facts.{name}]\n"));
    assert_eq!(run(&["check"]).code, 4);
    assert!(!run(&["schema", "audit"]).out.contains("pins catalog"));
    assert_eq!((run(&["lock"]).code, run(&["check"]).code), (0, 0));
}

#[test]
fn full_cycle_with_conflict_pin_and_release() {
    let d = demo();
    let dir = d.path();
    let go = |args: &[&str], code: i32| {
        let r = tdl(dir, args);
        assert_eq!(r.code, code, "{args:?}\n{}\n{}", r.out, r.err);
        r.json()
    };
    let apply = |code: i32| {
        let c: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("c.json")).unwrap()).unwrap();
        go(&["apply", "c.json", "--expect-revision", c["plan"]["base_revision"].as_str().unwrap()], code)
    };
    let edit = |a: &str, b: &str| {
        let p = dir.join("src/main.tdl");
        std::fs::write(&p, std::fs::read_to_string(&p).unwrap().replace(a, b)).unwrap();
    };
    go(&["mock", "init"], 0);
    go(&["plan", "--out", "c.json"], 0);
    assert_eq!(apply(0)["receipt"]["modeled"], true);
    // Pull accepts a manual edit as an override, a pin protects it from the program.
    go(&["mock", "edit", "scale1", "gain", "2.5"], 0);
    go(&["sync", "pull", "--dry-run"], 0);
    assert!(!dir.join("overrides/stage.json").exists());
    go(&["sync", "pull"], 0);
    go(&["sync", "pin", "main/scale1", "gain"], 0);
    assert!(std::fs::read_to_string(dir.join("overrides/stage.json")).unwrap().contains("\"pin\": true"));
    edit(":gain 2.0", ":gain 3.0");
    assert_eq!(go(&["plan"], 0)["operations"], json!([]));
    go(&["sync", "release", "main/scale1", "gain"], 0);
    assert_eq!(go(&["plan", "--out", "c.json"], 0)["operations"][0]["after"], 3.0);
    // Stale: the network moved after the plan.
    go(&["mock", "edit", "source1", "const0value", "0.5"], 0);
    assert_eq!(apply(3)["diagnostics"][0]["code"], "E710");
    go(&["plan", "--out", "c.json"], 0);
    apply(0);
    // Divergent edits need a decision; it is used once.
    go(&["mock", "edit", "scale1", "gain", "9.0"], 0);
    edit(":gain 3.0", ":gain 4.0");
    assert_eq!(go(&["plan"], 3)["conflicts"][0]["reason"], "divergent");
    go(&["plan", "--decide", "main/scale1#par.gain=live", "--out", "c.json"], 0);
    apply(0);
    assert_eq!(go(&["snapshot"], 0)["objects"][1]["params"]["gain"]["value"], 9.0);
    // A new session needs an explicit adoption.
    go(&["mock", "restart"], 0);
    assert_eq!(go(&["plan"], 3)["conflicts"][0]["code"], "E712");
    go(&["sync", "adopt", "--confirm-session", "sim-1"], 3);
    go(&["sync", "adopt", "--confirm-session", "sim-2"], 0);
    assert_eq!(go(&["plan"], 0)["operations"], json!([]));
    // A tampered overrides file is not silently used.
    put(dir, "overrides/stage.json", "{}");
    assert_eq!(go(&["plan"], 3)["diagnostics"][0]["code"], "E510");
}

#[test]
fn writes_are_disabled_by_default() {
    let d = demo();
    let m = std::fs::read_to_string(d.path().join("tdl.toml")).unwrap();
    put(d.path(), "tdl.toml", &m.replace("mutations = true", ""));
    assert_eq!(tdl(d.path(), &["mock", "init"]).code, 0);
    let p = tdl(d.path(), &["plan", "--out", "c.json"]).json();
    let r = tdl(d.path(), &["apply", "c.json", "--expect-revision", p["base_revision"].as_str().unwrap()]);
    assert_eq!((r.code, r.json()["diagnostics"][0]["code"].clone()), (2, json!("E703")));
    assert_eq!(tdl(d.path(), &["mock", "show"]).json()["state"]["writes"], 0);
}

#[test]
fn partial_and_lost_results_have_their_own_exit_code() {
    let d = demo();
    tdl(d.path(), &["mock", "init"]);
    let p = tdl(d.path(), &["plan", "--out", "c.json"]).json();
    let rev = p["base_revision"].as_str().unwrap();
    assert_eq!(tdl(d.path(), &["mock", "fault", "{\"fault\":\"lose_reply\"}"]).code, 0);
    assert_eq!(tdl(d.path(), &["apply", "c.json", "--expect-revision", rev, "--request-id", "a"]).code, 5);
    let s = tdl(d.path(), &["status"]).json();
    assert_eq!((s["requests"][0]["phase"].clone(), s["base"].clone()), (json!("unknown"), Value::Null));
    assert_eq!(tdl(d.path(), &["recover"]).code, 0);
    assert_eq!(tdl(d.path(), &["status"]).json()["base"]["operators"], 3);
}

#[test]
fn import_and_reuse() {
    let d = tempfile::tempdir().unwrap();
    let doc = root().join("examples/offline/stage.tdxn");
    let r = tdl(d.path(), &["import", doc.to_str().unwrap(), "--out", "imported"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let again = tdl(d.path(), &["plan", "imported/imported.tdl", "--against", doc.to_str().unwrap()]);
    assert_eq!(again.json()["operations"], json!([]), "{}", again.out);
    assert_eq!(tdl(d.path(), &["import", doc.to_str().unwrap(), "--out", "imported"]).code, 2);
}

#[test]
fn simulation_and_suites() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "in.json", "[{\"audio\": 0.0}, {\"audio\": 1.0}]");
    let cube = workspace().join("examples/offline/cube.tdl");
    let r = tdl(
        d.path(),
        &["sim", cube.to_str().unwrap(), "--inputs", d.path().join("in.json").to_str().unwrap(), "--frames", "2", "--demand", "glow"],
    )
    .json();
    assert!((r["frames"][1]["outputs"]["glow"].as_f64().unwrap() - 0.378_854_842).abs() < 1e-6);
    let r = tdl(workspace(), &["test", "--suite", "regression"]);
    assert_eq!((r.code, r.json()["failed"].clone()), (0, json!(0)), "{}", r.out);
}

fn session(input: &str) -> Vec<Value> {
    let r = tdl_in(workspace(), &["repl", "--offline"], input);
    r.out.lines().filter(|l| l.starts_with("{\"")).filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[test]
fn repl_session_with_failed_redefinition() {
    let v = session(
        "(defn double [[x F32]] F32\n  (* 2.0 x))\n\
         (double 1.5)\n\
         :type (double 1.0)\n\
         (defn double [[x F32]] F32 (missing x))\n\
         (double 1.5)\n\
         (defpatch p [[x (Signal F32)]] (outputs :y (lag (* x (double 1.0)) :key \"l\" :attack (seconds 0.0) :release (seconds 0.0))))\n\
         :trace p 2 [{\"x\": 1.0}, {\"x\": 0.5}]\n\
         (defn double [[x F32]] F32 (* 3.0 x))\n\
         :trace p 1 {\"x\": 1.0}\n\
         :undo\n\
         (double 1.5)\n\
         :anf p\n\
         :test p y 2.0 {\"x\": 1.0}\n\
         :nonsense\n\
         :quit\n",
    );
    let res = |i: usize| v[i]["result"].clone();
    assert_eq!(res(1)["value"], 3.0);
    assert_eq!(res(2)["type"], "F32");
    assert_eq!((v[3]["ok"].clone(), v[3]["diagnostics"][0]["code"].clone()), (json!(false), json!("E201")));
    assert_eq!(res(4)["value"], 3.0, "a failed redefinition keeps the old one");
    assert_eq!((res(6)["frames"][0]["outputs"]["y"].clone(), res(6)["frames"][1]["outputs"]["y"].clone()), (json!(2.0), json!(1.0)));
    assert_eq!(res(8)["frames"][0]["outputs"]["y"], 3.0);
    assert_eq!(res(8)["state_kept"].as_array().unwrap().len(), 1);
    assert_eq!(res(10)["value"], 3.0);
    assert!(res(11)["anf"].to_string().contains("lag"));
    assert_eq!(res(12)["passed"], true);
    assert_eq!(v[13]["ok"], false);
}

#[test]
fn repl_plans_and_applies_on_the_simulated_host() {
    let stage = |g: &str| {
        format!(
            "(defpatch main [] (let [src (td/constantCHOP :id \"source1\" :const0value 0.25) scaled (td/mathCHOP :id \"scale1\" :inputs [src] :gain {g})] (outputs :value scaled)))\n"
        )
    };
    let v = session(
        &(stage("2.0")
            + ":preview\n:attach\n:preview\n:apply\n"
            + &stage("3.0")
            + ":diff\n:preview\n:edit scale1 gain 5.0\n:pull\n:apply main/scale1#par.gain=source\n:preview\n:why main/scale1 gain\n:undo\n:preview\n"),
    );
    let res = |i: usize| v[i]["result"].clone();
    assert_eq!(v[1]["diagnostics"][0]["code"], "E801");
    assert_eq!(res(3)["operations"].as_array().unwrap().len(), 2);
    assert_eq!((res(4)["outcome"].clone(), res(4)["modeled"].clone()), (json!("confirmed"), json!(true)));
    assert_eq!(res(6)["changed"].as_array().unwrap().len(), 1);
    assert_eq!(res(7)["operations"].as_array().unwrap().len(), 1);
    assert_eq!(res(9)["conflicts"][0]["address"], "main/scale1#par.gain");
    assert_eq!(res(10)["outcome"], "confirmed");
    assert_eq!(res(11)["operations"], json!([]));
    assert!(res(12)["origins"][0]["source"][0].as_str().unwrap().ends_with("3.0"));
    // Undo changes the draft only. The host change shows up as a new plan.
    assert_eq!(res(14)["operations"][0]["after"], 2.0);
}

#[test]
fn cook_commands() {
    let d = tempfile::tempdir().unwrap();
    let stage = root().join("examples/offline/stage.tdl");
    let stage = stage.to_str().unwrap();
    let r = tdl(&root(), &["cook", "analyze", stage]);
    assert_eq!(r.code, 0, "{}", r.err);
    let v = r.json();
    assert_eq!(v["summary"]["cooks"], json!({"min": 3, "max": 3}));
    assert!(v["model"]["status"].as_str().unwrap().contains("not an observation"));
    let r = tdl(&root(), &["cook", "explain", "main/scale1", stage]);
    assert!(r.json()["why"][0].as_str().unwrap().contains("main/result1"));
    let near = tdl(&root(), &["cook", "explain", "main/scale2", stage]);
    assert_eq!(near.code, 2);
    assert!(near.out.contains("did you mean main/scale1?"));
    // A scenario file, and a fixture that can be simulated again.
    let scenario = root().join("examples/offline/scenario.json");
    let out = d.path().join("stage.json");
    let r = tdl(&root(), &["cook", "simulate", stage, "--scenario", scenario.to_str().unwrap(), "--fixture", out.to_str().unwrap()]);
    assert_eq!(r.json()["summary"]["cooks"], json!({"min": 5, "max": 5}));
    let f: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    put(d.path(), "graph.json", &f["graph"].to_string());
    put(d.path(), "scenario.json", &f["scenario"].to_string());
    let (g, s) = (d.path().join("graph.json"), d.path().join("scenario.json"));
    let again = tdl(&root(), &["cook", "simulate", g.to_str().unwrap(), "--scenario", s.to_str().unwrap()]);
    assert_eq!(again.json()["summary"]["cooks"], f["predicted"]["total"]);
    let r = tdl(&root(), &["cook", "compare", "examples/offline/meters.tdl", "--patch", "meters", "--opt-levels", "0,1", "--frames", "10"])
        .json();
    let c = &r["comparison"];
    assert!(c["O1"]["cooks"]["max"].as_u64() < c["O0"]["cooks"]["max"].as_u64());
    assert_eq!(tdl(&root(), &["cook", "coverage"]).json()["coverage"]["properties"]["time"]["experimentally_verified"], 0);
    for bad in [
        &["cook", "analyze", stage, "--frames", "0"][..],
        &["cook", "simulate", stage, "--input", "x"],
        &["cook", "compare", "--opt-levels", "0,7", stage],
    ] {
        assert_eq!(tdl(&root(), bad).code, 2, "{bad:?}");
    }
}

#[test]
fn an_override_brings_no_code_that_the_project_does_not_list() {
    let d = demo();
    let dir = d.path();
    let code = "def onStart():\n    return\n";
    let toml = std::fs::read_to_string(dir.join("tdl.toml")).unwrap();
    let source = r#"(module stage) (defpatch main [] (outputs :x (td/executeDAT :id "x")))"#;
    put(dir, "src/main.tdl", source);
    put(dir, "start.py", code);
    put(dir, "overrides/stage.json", &json!({"fields": {"main/x": {"content": {"value": code}}}}).to_string());
    let policy = |rules: &str| put(dir, "tdl.toml", &format!("{toml}\n[policy]\nlevel = \"declared\"\n{rules}"));
    let plan = || tdl(dir, &["plan"]);
    policy("");
    assert_eq!(tdl(dir, &["mock", "init"]).code, 0);
    let r = plan();
    assert_eq!((r.code, &r.json()["diagnostics"][0]["code"]), (1, &json!("E610")), "{}", r.out);
    let pinned = |sha: &str| format!("[[policy.assets]]\npath = \"start.py\"\nsha256 = \"{sha}\"\n");
    policy(&pinned(&"0".repeat(64)));
    assert_eq!(plan().json()["diagnostics"][0]["code"], "E610");
    // Listed, with the hash of the file or without one.
    for rules in [pinned(&tdl::canon::sha256_hex(code.as_bytes())), "[[policy.assets]]\npath = \"start.py\"\n".into()] {
        policy(&rules);
        let r = plan();
        assert_eq!((r.code, &r.json()["operations"][0]["content"]), (0, &json!(code)), "{}", r.out);
    }
    // The policy without limits takes it as it is.
    put(dir, "tdl.toml", &toml);
    assert_eq!(plan().code, 0);
}

/// A project at O1 with this body of its program.
fn optimized(body: &str) -> tempfile::TempDir {
    let d = demo();
    let m = std::fs::read_to_string(d.path().join("tdl.toml")).unwrap();
    put(d.path(), "tdl.toml", &format!("{m}\n[optimization]\nlevel = \"O1\"\n"));
    program(d.path(), body);
    d
}

fn program(dir: &Path, body: &str) {
    put(dir, "src/main.tdl", &format!("(module main)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n  {body})\n"));
}

const ONE: &str = "(let [b (* x 2.0) q (+ b y)] (outputs :q q))";
/// `a` and `b` compute the same, so one operator is enough. Which one depends on what a network has already.
const TWINS: &str = "(let [a (* x 2.0) b (* x 2.0) p (* a y) q (+ b y)] (outputs :p p :q q))";

/// What `check` says, what `build` prints apart from times, and every file that it writes.
fn built(dir: &Path) -> (Value, Value, BTreeMap<String, Vec<u8>>) {
    let run = |args: &[&str]| {
        let r = tdl(dir, args);
        assert_eq!(r.code, 0, "{args:?}: {} {}", r.out, r.err);
        r.json()
    };
    let _ = std::fs::remove_dir_all(dir.join("built"));
    let (check, mut build) = (run(&["check"]), run(&["build", "--out", "built"]));
    build.as_object_mut().unwrap().remove("timing");
    let files = std::fs::read_dir(dir.join("built")).unwrap().map(|f| f.unwrap().path());
    (check, build, files.map(|f| (f.file_name().unwrap().to_str().unwrap().to_string(), std::fs::read(f).unwrap())).collect())
}

/// Sends the program to the simulated host.
fn sent(dir: &Path, more: &[&str]) -> Value {
    let p = tdl(dir, &[&["plan", "--out", "c.json"], more].concat());
    assert_eq!(p.code, 0, "{} {}", p.out, p.err);
    let r = tdl(dir, &["apply", "c.json", "--expect-revision", p.json()["base_revision"].as_str().unwrap()]);
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    p.json()
}

fn object(dir: &Path, id: &str) -> Value {
    let all = tdl(dir, &["snapshot"]).json();
    all["objects"].as_array().unwrap().iter().find(|o| o["logical_id"] == id).cloned().unwrap_or(Value::Null)
}

#[test]
fn an_ordinary_build_knows_nothing_of_a_session() {
    let fresh = optimized(TWINS);
    let want = built(fresh.path());
    assert!(want.2.contains_key("optimization.json"));
    assert_eq!(built(fresh.path()), want, "twice the same");

    // Here a network has `b` already, so for it the shared operator is `b` and not `a`.
    let d = optimized(ONE);
    let dir = d.path();
    assert_eq!(tdl(dir, &["mock", "init"]).code, 0);
    sent(dir, &[]);
    program(dir, TWINS);
    assert_eq!(built(dir), want, "a confirmed base");
    let kept = tdl(dir, &["plan"]).json();
    let gone = |v: &Value| v["operations"].as_array().unwrap().iter().any(|o| o["kind"] == "DeleteNode");
    assert!(!gone(&kept), "{kept}");
    let network = |v: &Value| v["operations"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(!network(&kept).iter().any(|i| i.starts_with("main/a")), "the plan keeps `b`: {kept}");
    let native: Value = serde_json::from_slice(&want.2["native.json"]).unwrap();
    assert!(native["nodes"].as_array().unwrap().iter().any(|n| n["id"].as_str().unwrap().starts_with("main/a")), "the build has `a`");

    // A decision about a conflict, and files that nobody can read.
    let session = dir.join(".tdl/sessions/stage");
    put(&session, "decisions.json", "{\"main/b/mul#par.gain\": \"live\"}");
    assert_eq!(built(dir), want, "a decision");
    put(&session, "decisions.json", "broken");
    put(&session, "base.json", "broken");
    assert_eq!(built(dir), want, "a session that nobody can read");
    for args in [&["explain", "main/q"][..], &["build", "--emit", "optimization"], &["cook", "analyze"]] {
        // For a person they name the file with its directory.
        let out = |d: &Path| tdl(d, args).out.replace(d.canonicalize().unwrap().to_str().unwrap(), "HERE");
        assert_eq!(out(dir), out(fresh.path()), "{args:?}");
    }
    assert_eq!(tdl(dir, &["plan"]).code, 2, "a plan needs it");
}

#[test]
fn a_manual_value_of_a_shared_operator_survives_while_builds_stay_the_same() {
    let d = optimized(TWINS);
    let dir = d.path();
    let want = built(dir);
    assert_eq!(tdl(dir, &["mock", "init"]).code, 0);
    sent(dir, &[]);
    let shared = ["main/a/mul", "main/a"].into_iter().find(|i| !object(dir, i).is_null()).unwrap().to_string();
    let name = object(dir, &shared)["name"].as_str().unwrap().to_string();
    assert_eq!(tdl(dir, &["mock", "edit", &name, "gain", "5.0"]).code, 0);
    let r = tdl(dir, &["plan"]);
    assert_eq!((r.code, r.json()["conflicts"][0]["code"].as_str()), (3, Some("E521")), "{}", r.out);
    assert_eq!(built(dir), want, "an edit that waits for a decision");
    // The edit belongs to this value alone, so the other one gets an operator of its own.
    let address = r.json()["conflicts"][0]["address"].as_str().unwrap().to_string();
    assert_eq!(tdl(dir, &["sync", "resolve", &address, "live"]).code, 0);
    assert_eq!(built(dir), want, "a decision that waits for a plan");
    sent(dir, &[]);
    assert_eq!(object(dir, &shared)["params"]["gain"]["value"], 5.0);
    let twin = object(dir, &shared.replace("main/a", "main/b"));
    assert_eq!(twin["params"]["gain"]["value"], 2.0, "{twin}");
    assert_eq!(tdl(dir, &["plan"]).json()["operations"], json!([]));

    // The file of overrides belongs to the project. With it every computer builds the same, and the report names it.
    let now = built(dir);
    assert!(want.1["inputs"]["overrides"].is_null() && now.1["inputs"]["overrides"].is_string());
    let other = optimized(TWINS);
    put(other.path(), "overrides/stage.json", &std::fs::read_to_string(dir.join("overrides/stage.json")).unwrap());
    assert_eq!(built(other.path()), now);
}

#[test]
fn the_report_of_a_build_names_every_input() {
    let d = optimized("(let [t (td/textDAT :id \"t\" :content (asset \"note.txt\"))] (outputs :t t))");
    let dir = d.path();
    let m = std::fs::read_to_string(dir.join("tdl.toml")).unwrap();
    put(dir, "tdl.toml", &format!("{m}\n[policy]\nlevel = \"open\"\n"));
    put(dir, "note.txt", "one");
    let inputs = |args: &[&str]| {
        let r = tdl(dir, &[args, &["build"]].concat());
        assert_eq!(r.code, 0, "{} {}", r.out, r.err);
        r.json()["inputs"].clone()
    };
    let first = inputs(&[]);
    assert_eq!(first, inputs(&[]));
    assert_eq!(first, tdl(dir, &["check"]).json()["inputs"]);
    assert_eq!(first["assets"]["note.txt"], tdl::canon::sha256_hex(b"one"));
    let differ = |a: &Value, b: &Value| a.as_object().unwrap().keys().filter(|k| a[*k] != b[*k]).cloned().collect::<Vec<_>>();
    put(dir, "note.txt", "two");
    assert_eq!(differ(&first, &inputs(&[])), ["assets"]);
    put(dir, "note.txt", "one");
    assert!(dir.join(".tdl/build/stage/optimization.json").exists());
    assert_eq!(differ(&first, &inputs(&["--opt-level", "O0"])), ["optimizer"]);
    assert!(!dir.join(".tdl/build/stage/optimization.json").exists(), "it belongs to another build");
    put(dir, "tdl.toml", &format!("{m}\n[policy]\nlevel = \"open\"\n[budget]\nnodes = 90000\n"));
    assert_eq!(differ(&first, &inputs(&[])), ["budget"]);
}

// ---------------------------------------------------------------- one state for the optimizer and the merge

/// Takes every operator out of the simulated network, as opening the TouchDesigner project without saving does.
fn lose_network(dir: &Path) {
    let file = dir.join(".tdl/mock.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    v["snapshot"]["objects"] = json!([]);
    std::fs::write(file, v.to_string()).unwrap();
}

/// Sends the program to a host that stops after so many operations.
#[track_caller]
fn stopped_after(dir: &Path, count: usize) {
    assert_eq!(tdl(dir, &["mock", "fault", &format!("{{\"fault\":\"stop_after\",\"count\":{count}}}")]).code, 0);
    let p = planned(dir, &["--out", "c.json"]);
    let r = tdl(dir, &["apply", "c.json", "--expect-revision", p["base_revision"].as_str().unwrap()]);
    assert_eq!(r.json()["diagnostics"][0]["code"], "E721", "{} {}", r.out, r.err);
}

#[track_caller]
fn planned(dir: &Path, more: &[&str]) -> Value {
    let r = tdl(dir, &[&["plan"], more].concat());
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    r.json()
}

fn creates(plan: &Value) -> Vec<&str> {
    let made = plan["operations"].as_array().unwrap().iter().filter(|o| o["kind"] == "CreateNode");
    made.map(|o| o["id"].as_str().unwrap()).collect()
}

fn says(plan: &Value, note: &str) -> bool {
    plan["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains(note))
}

/// A project whose network has `b`, while the program could as well share `a`.
fn with_b() -> tempfile::TempDir {
    let d = optimized(ONE);
    assert_eq!(tdl(d.path(), &["mock", "init"]).code, 0);
    sent(d.path(), &[]);
    program(d.path(), TWINS);
    d
}

#[test]
fn a_lost_network_is_planned_like_a_new_one() {
    let fresh = optimized(TWINS);
    assert_eq!(tdl(fresh.path(), &["mock", "init"]).code, 0);
    let want = planned(fresh.path(), &[]);
    let d = with_b();
    let dir = d.path();
    assert!(!creates(&planned(dir, &[])).iter().any(|i| i.starts_with("main/a")), "the network keeps `b`");
    lose_network(dir);
    let now = planned(dir, &[]);
    assert!(says(&now, "nothing of the earlier network is left"));
    // What the lost network had shared says nothing about the new one.
    assert_eq!(now["operations"], want["operations"]);
    // Neither does a decision about one of its conflicts.
    put(&dir.join(".tdl/sessions/stage"), "decisions.json", "{\"main/b/mul#par.gain\": \"live\"}");
    assert_eq!(planned(dir, &[])["operations"], want["operations"]);
}

#[test]
fn a_document_is_compared_with_the_program_alone() {
    let d = with_b();
    let r = tdl(d.path(), &["build", "--emit", "tdxn", "--out", "own.tdxn"]);
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    // The document has `a`, as every build. What the network of this computer shares is no part of it.
    assert_eq!(planned(d.path(), &["--against", "own.tdxn"])["operations"], json!([]));
}

#[test]
fn a_lost_network_that_was_rebuilt_in_part_goes_on() {
    let d = with_b();
    let dir = d.path();
    lose_network(dir);
    // It stops twice, each time after one more operator.
    for step in 1..=2 {
        stopped_after(dir, 1);
        let p = planned(dir, &[]);
        assert!(says(&p, "goes on with the operators that it had made"), "{step}: {p}");
        assert!(!says(&p, "deleted by hand"), "{step}: {p}");
        // It still builds what it began, and not what the lost network had.
        let there = tdl(dir, &["snapshot"]).json();
        assert_eq!(there["objects"].as_array().unwrap().len(), step);
        assert!(
            there["objects"].as_array().unwrap().iter().all(|o| !creates(&p).contains(&o["logical_id"].as_str().unwrap())),
            "{step}: {p}"
        );
    }
    sent(dir, &[]);
    let p = planned(dir, &[]);
    assert_eq!(p["operations"], json!([]), "{p}");
    // The finished request counts now, and not those that stopped before it.
    assert!(!says(&p, "goes on with"), "{p}");
}

#[test]
fn an_edit_between_a_stop_and_the_next_plan_stays() {
    let d = optimized(ONE);
    let dir = d.path();
    assert_eq!(tdl(dir, &["mock", "init"]).code, 0);
    sent(dir, &[]);
    lose_network(dir);
    let all = creates(&planned(dir, &[])).len();
    stopped_after(dir, all - 1);
    let objects = tdl(dir, &["snapshot"]).json()["objects"].clone();
    let (id, name) = objects
        .as_array()
        .unwrap()
        .iter()
        .find(|o| !o["params"]["gain"].is_null())
        .map(|o| (o["logical_id"].as_str().unwrap().to_string(), o["name"].as_str().unwrap().to_string()))
        .unwrap();
    assert_eq!(tdl(dir, &["mock", "edit", &name, "gain", "7.0"]).code, 0);
    sent(dir, &[]);
    assert_eq!(object(dir, &id)["params"]["gain"]["value"], 7.0);
    assert_eq!(planned(dir, &[])["operations"], json!([]));
}

#[test]
fn receipts_of_an_earlier_session_prove_nothing() {
    let d = with_b();
    let dir = d.path();
    lose_network(dir);
    stopped_after(dir, 1);
    assert_eq!(tdl(dir, &["mock", "restart"]).code, 0);
    let r = tdl(dir, &["plan"]);
    // Somebody has to say that this is still the same network.
    let named = r.json()["conflicts"].as_array().is_some_and(|c| c.iter().any(|c| c["reason"] == "identity"));
    assert!(r.code != 0 && (named || r.out.contains("E731")), "{}", r.out);
}

#[test]
fn a_lost_network_is_not_recorded_as_deleted_by_hand() {
    let d = with_b();
    let dir = d.path();
    let base = || std::fs::read(dir.join(".tdl/sessions/stage/base.json")).unwrap();
    // Without another change nothing else would stop it.
    program(dir, ONE);
    let before = base();
    lose_network(dir);
    for args in [&["sync", "pull"][..], &["sync", "pull", "--dry-run"]] {
        let r = tdl(dir, args);
        assert!(r.code != 0 && r.out.contains("nothing of the network is left"), "{args:?}: {}", r.out);
    }
    assert_eq!(base(), before);
    assert!(!creates(&planned(dir, &[])).is_empty());
}

// ---------------------------------------------------------------- files of a build

#[test]
fn a_build_removes_only_its_own_report() {
    let d = optimized(ONE);
    let dir = d.path();
    let build = |level: &str| tdl(dir, &["--opt-level", level, "build", "--out", "mine"]);
    let file = dir.join("mine/optimization.json");
    for other in ["{\"format\": \"webpack/5\", \"level\": \"O1\"}", "not JSON at all", "[]", ""] {
        put(dir, "mine/optimization.json", other);
        assert_eq!(build("O0").code, 0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), other);
    }
    // One of this compiler describes a network that is not beside it any more, also if an earlier version wrote it.
    assert_eq!(build("O1").code, 0);
    assert!(std::fs::read_to_string(&file).unwrap().contains("tdl.optimization/"));
    assert_eq!(build("O0").code, 0);
    assert!(!file.exists());
    put(dir, "mine/optimization.json", "{\"format\": \"tdl.optimization/1\"}");
    assert_eq!(build("O0").code, 0);
    assert!(!file.exists());
    // Nothing there is no error, and neither is a directory of that name.
    assert_eq!(build("O0").code, 0);
    std::fs::create_dir(&file).unwrap();
    assert_eq!(build("O0").code, 0);
    assert!(file.is_dir());
}

#[cfg(unix)]
#[test]
fn a_report_that_nobody_can_read_stops_the_build_before_it_writes() {
    use std::os::unix::fs::PermissionsExt;
    let d = optimized(ONE);
    let dir = d.path();
    put(dir, "mine/optimization.json", "{}");
    let file = dir.join("mine/optimization.json");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        return; // Nothing is closed to root.
    }
    let r = tdl(dir, &["--opt-level", "O0", "build", "--out", "mine"]);
    assert_eq!((r.code, &r.json()["diagnostics"][0]["code"]), (2, &json!("E801")), "{}", r.out);
    assert!(!dir.join("mine/native.json").exists());
}

#[test]
fn what_stops_a_network_is_named_the_same_in_every_directory() {
    // `lag1` depends on a unit that the program does not set, so the graph has a blocker with a place in the source.
    let body = "(let [c (td/constantCHOP :id \"c\") l (td/lagCHOP :id \"l\" :inputs [c] :lag1 (td-expr F32 :reads {:c (ref c)} :body (channel :c 0)))] (outputs :l l))";
    let (one, two) = (optimized(body), optimized(body));
    let (a, b) = (built(one.path()), built(two.path()));
    let native: Value = serde_json::from_slice(&a.2["native.json"]).unwrap();
    assert_eq!(native["blockers"][0]["primary"]["file"], "src/main.tdl", "{}", native["blockers"]);
    assert_eq!(a.2, b.2);
    let emitted = |d: &tempfile::TempDir| tdl(d.path(), &["build", "--emit", "native"]).out;
    assert_eq!(emitted(&one), emitted(&two));
}
