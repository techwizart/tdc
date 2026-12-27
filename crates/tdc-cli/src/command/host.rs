//! Commands that change nothing in TouchDesigner: `tdl snapshot`, `import`, `observe`, `verify` and `doctor`. `import` writes the source and its
//! overlay, `snapshot` and `observe` a file where one is asked for.
use super::args::Common;
use super::context::Ctx;
use super::output::{Output, exit_code, pretty, write_or};
use super::plan::{PlanArgs, Planned, plan_in};
use clap::Args;
use serde_json::json;
use std::path::PathBuf;
use tdl::client::Store;
use tdl::diag::{Res, err};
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
    /// Write a small JPEG of one image operator, up to 1280x720. It does not show the real resolution
    #[arg(long)]
    preview: Option<PathBuf>,
}

pub(super) fn observe(c: &Common, a: ObserveArgs) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let base = Store::read_base(&x.p.session_dir())?;
    let names: Vec<String> =
        a.names.into_iter().map(|n| base.as_ref().and_then(|b| b.objects.get(&n)).map_or(n, |o| o.name.clone())).collect();
    if a.preview.is_some() && names.len() != 1 {
        return err("E801", "--preview needs exactly one operator");
    }
    let mut v = x.p.connect()?.observe(&x.p.manifest.project.id, &x.p.info().root, &names, a.samples, a.cook, a.preview.is_some())?;
    if let Some(o) = &a.preview {
        let one = &mut v["operators"][0];
        if let Some(t) = one["preview_jpeg_base64"].as_str() {
            let data = tdl::hosts::base64(t)?;
            write_atomic(o, &data)?;
            one["preview"] = json!({"written": o, "bytes": data.len()});
            one.as_object_mut().expect("an object").remove("preview_jpeg_base64");
        }
    }
    v["ok"] = json!(true);
    Ok(Output::Json(v))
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
