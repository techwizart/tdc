//! Commands that change nothing in TouchDesigner: `tdl snapshot`, `import`, `observe`, `verify` and `doctor`. `import` writes the source and its
//! overlay, `snapshot` and `observe` a file where one is asked for.
use super::args::Common;
use super::context::Ctx;
use super::output::{Output, exit_code, pretty, write_or};
use super::plan::{PlanArgs, Planned, plan_in};
use super::series::{self, Series};
use super::trial::Trial;
use clap::Args;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::client::{Client, Store};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::{publish, write_atomic};
use tdl::project::read_file;

pub(super) fn snapshot(c: &Common, out: Option<PathBuf>, adopt: &[String]) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let s = x.observe(None, adopt)?.0;
    Ok(match write_or(out.as_ref(), pretty(&json!(s)))? {
        Some(t) => Output::Raw(t),
        None => Output::Json(
            json!({"ok": true, "written": out, "revision": s.revision(), "session": s.session, "complete": s.complete, "objects": s.objects.len()}),
        ),
    })
}

#[derive(Args)]
pub(super) struct ImportArgs {
    input: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value = "imported")]
    module: String,
    /// Overwrite existing output files
    #[arg(long)]
    replace: bool,
}

pub(super) fn import(c: &Common, a: ImportArgs) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let original = read_file(&a.input)?;
    let s = x.read_snapshot(&a.input)?;
    let level = x.p.manifest.policy.level;
    let mut i = tdl::import::import_for(&s, &a.module, &x.patch, &x.p.target, level, &x.p.budget())?;
    // The document itself, because reading it expands shared defaults and older notations.
    i.overlay["original"] = json!(original);
    let strict = if s.synthetic_identity { tdl::tdxn::validate(&tdl::tdxn::parse(&original)?, &x.p.target) } else { Ok(vec![]) };
    let (valid, open) = match strict {
        Ok(open) => (json!("passed"), open),
        Err(d) => (json!(d), vec![]),
    };
    let source = a.out.join(format!("{}.tdl", a.module.replace('.', "/")));
    let overlay = a.out.join("overlay.json");
    // The source comes last: once it exists, the import is complete.
    publish(&[(overlay.clone(), pretty(&i.overlay).into_bytes()), (source.clone(), i.source.into_bytes())], a.replace)?;
    Ok(Output::Json(
        json!({"ok": true, "source": source, "overlay": overlay, "report": i.report, "complete": s.complete, "strict_validation": valid, "unknown": open}),
    ))
}

#[derive(Args)]
pub(super) struct ObserveArgs {
    /// Operator names, or logical ids such as main/scale1
    #[arg(required = true)]
    names: Vec<String>,
    /// Samples per channel, at most 64
    #[arg(long, default_value_t = 1)]
    samples: u32,
    /// Cook the operators first
    #[arg(long)]
    cook: bool,
    /// Write a JPEG of one image operator. A larger one is scaled down into 1280x720; the answer has both sizes. An older file there is removed first
    #[arg(long)]
    preview: Option<PathBuf>,
    /// Write so many pictures one after the other, at most 32: look-001.jpg, look-002.jpg and so on for `--preview look.jpg`. The answer has the frame of each
    #[arg(long, requires = "preview")]
    frames: Option<u32>,
    /// Seconds from one picture to the next, 0 to 60. Default: 1
    #[arg(long, requires = "frames")]
    every: Option<f64>,
    /// Count for so many seconds, 1 to 60, how often the operators update by themselves. Cooks nothing and takes no pictures, because both would change the result
    #[arg(long, conflicts_with_all = ["cook", "frames", "preview"])]
    rate: Option<f64>,
    /// Look while a control of a component holds another value: OPERATOR#Name=VALUE, such as main/stage#Shot=face. Repeat for more. The earlier values come back
    /// afterwards; what built up meanwhile, such as feedback and counters, does not
    #[arg(long)]
    with: Vec<String>,
    /// Seconds between setting and looking, 0 to 30. Default: 0.5
    #[arg(long, requires = "with")]
    settle: Option<f64>,
}

pub(super) fn observe(c: &Common, a: ObserveArgs) -> Res<Output> {
    if a.preview.is_some() && a.names.len() != 1 {
        return err("E801", "--preview needs exactly one operator");
    }
    let series = Series::read(a.frames, a.every, a.rate)?;
    let trial = Trial::read(&a.with, a.settle, series.map_or(0.0, Series::lasts))?;
    let files = match (&a.preview, series) {
        (Some(o), Some(s)) => s.files(o),
        (o, _) => o.iter().cloned().collect(),
    };
    // Whatever fails from here on, nobody can take an older picture for the new one.
    if let Some(e) = files.iter().filter_map(|o| std::fs::remove_file(o).err()).find(|e| e.kind() != std::io::ErrorKind::NotFound) {
        return err("E801", format!("the older picture cannot be replaced: {e}"));
    }
    let x = Ctx::new(c, None)?;
    let base = Store::read_base(&x.p.session_dir())?;
    let names: Vec<String> =
        a.names.into_iter().map(|n| base.as_ref().and_then(|b| b.objects.get(&n)).map_or(n, |o| o.name.clone())).collect();
    let mut client = x.p.connect()?;
    let look = |client: &mut Client, trial: Option<&str>| {
        let mut once = || client.observe(&x.p.manifest.project.id, &x.p.info().root, &names, a.samples, a.cook, a.preview.is_some());
        match series {
            None => Ok((once()?, vec![])),
            Some(Series::Frames(_, every)) => Ok(series::frames(&files, every, &names[0], trial, once)),
            Some(Series::Rate(seconds)) => Ok((series::rate(seconds, trial, once)?, vec![])),
        }
    };
    let single = files.first().filter(|_| series.is_none());
    let Some(trial) = trial else {
        let (mut v, mut wrong) = look(&mut client, None)?;
        if let Some(o) = single {
            wrong.extend(picture(&mut v["operators"][0], o, &names[0])?.map(|d| *d));
        }
        return Ok(seen(v, wrong));
    };
    let l = trial.look(&x, base.as_ref(), &mut client, |client, id| look(client, Some(id)))?;
    let mut wrong: Vec<Diagnostic> = l.problem.into_iter().map(|d| *d).collect();
    let mut v = match l.seen {
        Ok((v, more)) => {
            wrong.extend(more);
            v
        }
        Err(d) => {
            wrong.push(*d);
            json!({})
        }
    };
    if let Some(o) = single.filter(|_| v["operators"].is_array()) {
        let one = &mut v["operators"][0];
        if l.whole {
            wrong.extend(picture(one, o, &names[0])?.map(|d| *d));
        } else {
            no_data(one);
        }
    }
    v["trial"] = l.report;
    Ok(seen(v, wrong))
}

/// A complete answer, or one that says what is wrong with it. The first problem decides about the exit code.
fn seen(mut v: Value, wrong: Vec<Diagnostic>) -> Output {
    v["ok"] = json!(wrong.is_empty());
    // Only good for comparing two answers.
    v.get_mut("operators")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
        .for_each(|o| drop(o.remove("clock")));
    let Some(first) = wrong.first() else { return Output::Json(v) };
    let code = exit_code(&first.code);
    v["diagnostics"] = json!(wrong);
    Output::Failed(v, code)
}

/// Writes the picture in the answer for one operator to a file and says so there instead. Returns why there is none.
pub(super) fn picture(one: &mut Value, to: &Path, name: &str) -> Res<Option<Box<Diagnostic>>> {
    let Some(t) = one["preview_jpeg_base64"].as_str() else {
        let why = one["preview_unsupported"].as_str().unwrap_or("the bridge gave none");
        let mut d = Diagnostic::error("E801", format!("no picture of {name}: {why}"));
        if one["script_errors"].is_null() {
            d = d.fix(format!("{}, which makes larger images smaller", tdl::verify::NEWER), None);
        }
        return Ok(Some(d));
    };
    let data = tdl::hosts::base64(t)?;
    write_atomic(to, &data)?;
    // An older bridge sends only images that it does not have to change.
    let size = if one["preview_size"].is_null() { &one["size"] } else { &one["preview_size"] }.clone();
    one["preview"] = json!({"written": to, "bytes": data.len(), "size": size});
    no_data(one);
    Ok(None)
}

/// Takes the data of a picture out of the answer.
fn no_data(one: &mut Value) {
    if let Some(m) = one.as_object_mut() {
        ["preview_jpeg_base64", "preview_size"].iter().for_each(|k| drop(m.remove(*k)));
    }
}

pub(super) fn verify(c: &Common, outputs: &[String]) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let (n, same, deleted) = match plan_in(&x, PlanArgs::default())? {
        Planned::Ready { program, change, .. } => (*program, change.plan.operations.is_empty(), change.overrides.tombstones),
        Planned::Conflicts(_) => (x.native_for_network(None, &x.decisions(&[])?)?, false, Default::default()),
    };
    let mut v = tdl::verify::verify(&x.p, &n, outputs, same && deleted.is_empty())?;
    if !deleted.is_empty() {
        v["deleted_by_hand"] = json!(deleted);
    }
    Ok(if v["ok"] == json!(true) { Output::Json(v) } else { Output::Failed(v, 1) })
}

pub(super) fn doctor(c: &Common) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    Ok(match tdl::hosts::doctor(&x.p).report() {
        (v, None) => Output::Json(v),
        (v, Some(code)) => Output::Failed(v, exit_code(code)),
    })
}
