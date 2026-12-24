//! The installed binary: exit codes, output streams, files and scripted REPL sessions.
mod common;
use common::{read, root, workspace};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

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
    let mut c = Command::new(env!("CARGO_BIN_EXE_tdl"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The process may exit without reading its input.
    let _ = c.stdin.take().unwrap().write_all(input.as_bytes());
    let o = c.wait_with_output().unwrap();
    Run { code: o.status.code().unwrap(), out: String::from_utf8(o.stdout).unwrap(), err: String::from_utf8(o.stderr).unwrap() }
}

fn tdl(dir: &Path, args: &[&str]) -> Run {
    tdl_in(dir, args, "")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let at = to.join(f.file_name());
        if f.file_type().unwrap().is_dir() {
            copy_dir(&f.path(), &at);
        } else {
            std::fs::copy(f.path(), at).unwrap();
        }
    }
}

#[test]
fn schema_show_is_short_and_takes_several_classes() {
    let d = demo();
    let r = tdl(d.path(), &["schema", "show", "lagCHOP", "constantCHOP", "glslTOP"]);
    assert_eq!((r.code, r.err.as_str()), (0, ""));
    for want in [
        "lagCHOP  1 to ",
        "  lag1 lag2          float  unit: lagunit\n",
        "numbered: const0..., const1..., as many as needed",
        "glslTOP  0 to 3 inputs\n",
        "  + common (described with --all): autoexportroot ",
    ] {
        assert!(r.out.contains(want), "{want:?} is missing in\n{}", r.out);
    }
    assert!(!r.out.contains("  timeslice "));
    assert!(tdl(d.path(), &["schema", "show", "lagCHOP", "--all"]).out.contains("  timeslice          true/false\n"));
    // One wrong name does not hide the others.
    let r = tdl(d.path(), &["schema", "show", "noizeTOP", "nullTOP"]);
    assert_eq!(r.code, 0);
    assert!(r.out.contains("noizeTOP  is not in the catalog; did you mean noiseTOP?") && r.out.contains("\nnullTOP"), "{}", r.out);
    let r = tdl(d.path(), &["schema", "show", "noizeTOP"]);
    assert_eq!((r.code, r.json()["diagnostics"][0]["code"].as_str().unwrap().to_string()), (1, "E301".into()));
}

fn demo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    copy_dir(&root().join("examples/project"), d.path());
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
    put(dir, "good.tdl", &read("examples/stage.tdl"));
    put(dir, "bad.tdl", &read("examples/stage.tdl").replace(":gain", ":gian"));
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
fn build_is_deterministic_and_layout_independent() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let src = read("examples/stage.tdl");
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
    let r = tdl(workspace(), &["build", "examples/stage.tdl", "--target", "stage", "--emit", "tdxn-json"]);
    let want: Value = serde_json::from_str(&read("tests/fixtures/stage.json")).unwrap();
    assert_eq!(r.json(), want);
    let r = tdl(workspace(), &["build", "examples/stage.tdl", "--emit", "tdxn"]);
    assert_eq!(serde_yaml_ng::from_str::<Value>(&r.out).unwrap(), want);
}

#[test]
fn plan_against_a_document_is_the_fixture_edit() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "after.tdl", &read("examples/stage.tdl").replace(":gain 2.0", ":gain 3.0"));
    let doc = root().join("examples/stage.tdxn");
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
    let r = tdl(workspace(), &["explain", "main/scale1", "--field", "gain", "--file", "examples/stage.tdl"]).json();
    assert_eq!(r["origins"][0]["source"][0]["text"], "2.0");
    assert_eq!(r["origins"][0]["inverse"], "unique_literal");
    let s = &r["origins"][0]["source"][0];
    let at = format!("examples/stage.tdl:{}:{}", s["line"], s["column"]);
    let back = tdl(workspace(), &["explain", "--at", &at, "--file", "examples/stage.tdl"]).json();
    assert!(
        back["physical"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["physical"] == "main/scale1" && p["field"].as_str().unwrap_or("").ends_with("gain"))
    );
    let r = tdl(workspace(), &["explain", "main/h/mul", "--field", "gain", "--file", "examples/cube.tdl"]).json();
    assert_eq!(r["origins"][0]["source"][0]["text"], "2.2");
    assert_eq!(tdl(workspace(), &["explain", "main/nothing", "--file", "examples/stage.tdl"]).code, 1);
}

#[test]
fn schema_commands() {
    let r = tdl(workspace(), &["schema", "inspect", "mathCHOP", "gain", "--json"]).json();
    assert_eq!((r["kind"].as_str(), r["about"]["capability"].as_str()), (Some("Float"), Some("modeled_semantics")));
    let r = tdl(workspace(), &["schema", "inspect", "mathCHOPS"]);
    assert!(r.code == 1 && r.out.contains("mathCHOP?"));
    assert_eq!(tdl(workspace(), &["schema", "counts"]).json()["counts"]["fields"], 20704);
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
}

#[test]
fn corrections_reach_every_command_and_keep_old_locks() {
    let d = demo();
    let old = tempfile::tempdir().unwrap();
    for f in ["default.json", "td-2025.33550-windows.json", "adapters/stage-a.json"] {
        put(old.path(), f, &read(&format!("schemas/{f}")));
    }
    let schemas = old.path().to_str().unwrap();
    let text = "(module main)\n(defpatch main []\n  (let [where (td/noiseCHOP :id \"where\")\n        dots (td/geometryCOMP :id \"dots\" :instanceop (ref where))]\n    (outputs :dots dots)))\n";
    put(d.path(), "src/main.tdl", text);
    // A lock from a time without corrections stays valid, and the program that was refused then is accepted now.
    assert_eq!(tdl(d.path(), &["--schemas", schemas, "lock"]).code, 0);
    assert_eq!(tdl(d.path(), &["--schemas", schemas, "check"]).json()["diagnostics"][0]["code"], "E210");
    let r = tdl(d.path(), &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let r = tdl(d.path(), &["schema", "conflicts"]).json();
    assert_eq!((r["ok"].clone(), r["discrepancies"].clone()), (json!(true), json!(646)));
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
    let doc = root().join("examples/stage.tdxn");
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
    let cube = workspace().join("examples/cube.tdl");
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
    let stage = root().join("examples/stage.tdl");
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
    let scenario = root().join("examples/cook/scenario.json");
    let out = d.path().join("stage.json");
    let r = tdl(&root(), &["cook", "simulate", stage, "--scenario", scenario.to_str().unwrap(), "--fixture", out.to_str().unwrap()]);
    assert_eq!(r.json()["summary"]["cooks"], json!({"min": 5, "max": 5}));
    let f: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    put(d.path(), "graph.json", &f["graph"].to_string());
    put(d.path(), "scenario.json", &f["scenario"].to_string());
    let (g, s) = (d.path().join("graph.json"), d.path().join("scenario.json"));
    let again = tdl(&root(), &["cook", "simulate", g.to_str().unwrap(), "--scenario", s.to_str().unwrap()]);
    assert_eq!(again.json()["summary"]["cooks"], f["predicted"]["total"]);
    let r = tdl(&root(), &["cook", "compare", "examples/meters.tdl", "--patch", "meters", "--opt-levels", "0,1", "--frames", "10"]).json();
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
