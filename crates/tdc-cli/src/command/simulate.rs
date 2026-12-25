//! Commands that run the program in the CPU reference model: `tdl sim`, and `tdl test`, which compares the results.
use super::args::Common;
use super::context::Ctx;
use super::output::Output;
use clap::Args;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tdl::diag::{Diagnostic, Res, err};
use tdl::project::read_file;
use tdl::repl::inputs;
use tdl::sim::Sim;

#[derive(Args)]
pub(super) struct SimArgs {
    file: Option<PathBuf>,
    /// JSON object of inputs, or a list with one object per frame
    #[arg(long)]
    inputs: Option<PathBuf>,
    #[arg(long, default_value_t = 1)]
    frames: usize,
    #[arg(long, default_value_t = 60.0)]
    fps: f64,
    /// Outputs to demand. Default: all
    #[arg(long)]
    demand: Vec<String>,
}

pub(super) fn sim(c: &Common, a: SimArgs) -> Res<Output> {
    let x = Ctx::new(c, a.file.as_deref())?;
    let (name, text) = x.p.source(a.file.as_deref())?;
    let l = x.p.logical(&name, &text, &x.patch)?;
    let spec: Value = match a.inputs {
        Some(p) => serde_json::from_str(&read_file(&p)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", p.display())))?,
        None => json!({}),
    };
    if !(a.fps.is_finite() && a.fps > 0.0) || a.frames > 1_000_000 {
        return err("E801", "fps must be positive and frames at most 1000000");
    }
    let mut s = Sim::new(&l.program, &x.p.target)?;
    let demand: Vec<&str> = a.demand.iter().map(String::as_str).collect();
    let mut rows = vec![];
    for i in 0..a.frames {
        let row = spec.as_array().map_or(&spec, |a| a.get(i.min(a.len().saturating_sub(1))).unwrap_or(&Value::Null));
        let values = inputs(&l.program, row)?;
        rows.push(s.step(&values, (!demand.is_empty()).then_some(&demand[..]), 1.0 / a.fps)?.json());
    }
    Ok(Output::Json(json!({"ok": true, "model": "tdl CPU reference, not TouchDesigner", "frames": rows})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    file: PathBuf,
    #[serde(default)]
    patch: Option<String>,
    /// Expected diagnostic code.
    #[serde(default)]
    code: Option<String>,
    /// Fingerprint of the native graph.
    #[serde(default)]
    fingerprint: Option<String>,
    /// Frames with inputs and expected outputs.
    #[serde(default)]
    trace: Vec<Step>,
    #[serde(default = "fps")]
    fps: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    #[serde(default)]
    inputs: Value,
    outputs: BTreeMap<String, Value>,
}

fn fps() -> f64 {
    60.0
}

/// Suites are `tests/suites/NAME.json`: a list of cases with a file and an expectation.
pub(super) fn test(c: &Common, suite: &str) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    if !suite.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return err("E801", "a suite name is a plain word");
    }
    let path = x.p.dir.join("tests/suites").join(format!("{suite}.json"));
    let cases: Vec<Case> =
        serde_json::from_str(&read_file(&path)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display())))?;
    let mut rows = vec![];
    for k in &cases {
        let got = run(&x, k);
        let ok = match (&got, &k.code) {
            (Ok(()), None) => true,
            (Err(d), Some(c)) => d.code == *c,
            _ => false,
        };
        rows.push(json!({"name": k.name, "passed": ok, "diagnostic": got.err()}));
    }
    let failed = rows.iter().filter(|r| r["passed"] == false).count();
    let v = json!({"ok": failed == 0, "suite": suite, "passed": rows.len() - failed, "failed": failed, "cases": rows});
    Ok(if failed == 0 && !rows.is_empty() { Output::Json(v) } else { Output::Failed(v, 1) })
}

/// Compiles one case and compares every frame of its trace.
fn run(x: &Ctx, k: &Case) -> Res<()> {
    let (name, text) = x.p.source(Some(&x.p.dir.join(&k.file)))?;
    let n = x.p.native_without_baseline(&name, &text, k.patch.as_deref().unwrap_or(&x.patch))?;
    if let Some(f) = &k.fingerprint
        && *f != n.graph.fingerprint()
    {
        return Err(Diagnostic::error("E461", "the native graph changed").types(f, n.graph.fingerprint()));
    }
    let mut s = Sim::new(&n.logical.program, &x.p.target)?;
    for (i, t) in k.trace.iter().enumerate() {
        let f = s.step(&inputs(&n.logical.program, &t.inputs)?, None, 1.0 / k.fps)?;
        for (o, want) in &t.outputs {
            let got = f.output(o).map_or(Value::Null, |v| v.json());
            let near = matches!((got.as_f64(), want.as_f64()), (Some(a), Some(b)) if (a - b).abs() <= 1e-6);
            if !near && got != *want {
                return Err(Diagnostic::error("E461", format!("frame {i}, output {o}")).types(want, got));
            }
        }
    }
    Ok(())
}
