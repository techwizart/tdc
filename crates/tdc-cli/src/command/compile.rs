//! Commands about the program itself, without a host: `tdl check`, `build`, `explain` and `lock`.
use super::args::Common;
use super::context::Ctx;
use super::output::{Output, did_you_mean, pretty, write_or};
use clap::{Args, ValueEnum};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::diag::{CODES, Diagnostic, REPAIRS, Res, Span, err};
use tdl::files::write_atomic;
use tdl::graph::{Graph, Origin, OriginMap};
use tdl::optimizer::{Report, is_report};
use tdl::project::{GENERATOR, Options, Project, read_file};
use tdl::readiness::{Readiness, unsendable};

pub(super) fn check(c: &Common, file: Option<&Path>) -> Res<Output> {
    let x = Ctx::new(c, file)?;
    let (name, text) = x.p.source(file)?;
    let n = x.p.native_without_baseline(&name, &text, &x.patch)?;
    let l = &n.logical;
    let mut diags = n.graph.blockers.clone();
    diags.extend(l.warnings.iter().cloned());
    let r = Readiness::of(&n, &x.p.target);
    let not_sendable = unsendable(&n.graph, &x.p.target);
    Ok(Output::Json(
        json!({"ok": true, "can_be_sent": not_sendable.is_empty(), "not_sendable": not_sendable, "pulses": n.graph.pulses, "module": l.program.module, "patch": l.program.patch, "bindings": l.program.bindings.len(), "states": l.program.states.len(),
            "readiness": r, "unresolved": r.unresolved, "unmodeled": r.unmodeled, "diagnostics": diags, "runtime_facts": l.notes, "inputs": x.p.inputs(&x.patch, &n)?}),
    ))
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Emit {
    /// Native graph
    Native,
    /// Canonical logical program
    Logical,
    /// Readable A-normal form
    Anf,
    Tdxn,
    TdxnJson,
    /// Provenance map
    Origins,
    /// What the optimizer did and left alone. Needs O1
    Optimization,
    /// Operators and wires in every network, busiest first
    Shape,
}

#[derive(Args)]
pub(super) struct BuildArgs {
    file: Option<PathBuf>,
    #[arg(long, value_enum)]
    emit: Option<Emit>,
    #[arg(long, short)]
    out: Option<PathBuf>,
}

pub(super) fn build(c: &Common, a: BuildArgs) -> Res<Output> {
    let x = Ctx::new(c, a.file.as_deref())?;
    let (name, text) = x.p.source(a.file.as_deref())?;
    let Some(emit) = a.emit else { return build_all(&x, &name, &text, a.out) };
    Ok(match write_or(a.out.as_ref(), artifact(&x, &name, &text, emit)?)? {
        Some(t) => Output::Raw(t),
        None => Output::Json(json!({"ok": true, "written": a.out})),
    })
}

/// One result of the compiler as text.
fn artifact(x: &Ctx, name: &str, text: &str, emit: Emit) -> Res<String> {
    let logical = || x.p.logical(name, text, &x.patch);
    let native = || x.p.native_without_baseline(name, text, &x.patch);
    Ok(match emit {
        Emit::Logical => pretty(&logical()?.program.canonical()),
        Emit::Anf => logical()?.program.listing() + "\n",
        Emit::Native => pretty(&json!(portable_graph(x, native()?.graph))),
        Emit::Shape => pretty(&tdl::verify::shape(&native()?.graph)),
        Emit::Origins => pretty(&json!(portable(x, native()?.origins))),
        Emit::Optimization => {
            let r = x.p.native(name, text, &x.patch)?.logical.optimization;
            pretty(&json!(portable_report(
                x,
                r.ok_or_else(|| Diagnostic::error("E801", "there is no optimization report at O0; use --opt-level O1"))?
            )))
        }
        Emit::Tdxn | Emit::TdxnJson => {
            let g = native()?.graph;
            // A document describes a whole network, so it would say that nothing is above the component.
            if let Some(n) = g.nodes.iter().find(|n| n.params.get(tdl::graph::UNDER) == Some(&tdl::graph::Driver::KeepObserved)) {
                let m = format!("{} has `:under (keep-observed)`, a wire that only the network knows; TDXN has no form for it", n.name);
                let fix = "name the component above it with `:under (ref ...)`, or send the program through the bridge";
                return Err(tdl::diag::Diagnostic::error("E460", m).path(&n.id).fix(fix, None));
            }
            let doc = tdl::tdxn::export(&tdl::tdxn::snapshot_of(&g)?, GENERATOR, &x.p.target)?;
            tdl::tdxn::check(&doc, &x.p.target)?;
            if emit == Emit::Tdxn { tdl::tdxn::yaml(&doc) } else { pretty(&doc) }
        }
    })
}

/// The provenance map with the names of files as every computer has them.
fn portable(x: &Ctx, mut m: OriginMap) -> OriginMap {
    let spans = m.entries.iter_mut().flat_map(|o| o.spans.iter_mut().chain(&mut o.calls).chain(&mut o.macros));
    spans.for_each(|s| s.file = x.p.inside(&s.file));
    m.files = m.files.into_iter().map(|(f, h)| (x.p.inside(&f), h)).collect();
    m
}

/// The same for a graph. Only what blocks it names files.
fn portable_graph(x: &Ctx, mut g: Graph) -> Graph {
    for d in &mut g.blockers {
        let labels = d.secondary.iter_mut().map(|l| &mut l.span);
        d.primary.iter_mut().chain(labels).chain(&mut d.macro_stack).for_each(|s| s.file = x.p.inside(&s.file));
    }
    g
}

/// The same for the report of the optimizer.
fn portable_report(x: &Ctx, mut r: Report) -> Report {
    r.eliminated.iter_mut().for_each(|e| e.span.file = x.p.inside(&e.span.file));
    r
}

const REPORT: &str = "optimization.json";

/// Removes the report of an earlier build. The directory may be any one of a person, so a file or directory of that name that is something else
/// stays.
fn remove_report(p: &Path) -> Res<()> {
    let failed = |what: &str, e: std::io::Error| Diagnostic::error("E801", format!("cannot {what} {}: {e}", p.display()));
    if !p.is_file() {
        return Ok(());
    }
    let text = std::fs::read(p).map_err(|e| failed("tell whether an earlier build wrote", e))?;
    if is_report(&text) {
        std::fs::remove_file(p).map_err(|e| failed("remove", e))?;
    }
    Ok(())
}

/// Writes every result into the build directory and prints a summary.
fn build_all(x: &Ctx, name: &str, text: &str, out: Option<PathBuf>) -> Res<Output> {
    let start = std::time::Instant::now();
    let mut n = x.p.native(name, text, &x.patch)?;
    let total = start.elapsed();
    let dir = out.unwrap_or_else(|| x.p.dir.join(".tdl/build").join(&x.p.name));
    let mut files = vec![
        ("native.json", json!(portable_graph(x, n.graph.clone()))),
        ("origins.json", json!(portable(x, std::mem::take(&mut n.origins)))),
        ("logical.json", n.logical.program.canonical()),
    ];
    let report = n.logical.optimization.take().map(|r| portable_report(x, r));
    match &report {
        Some(r) => files.push((REPORT, json!(r))),
        // One of an earlier build at another level would describe a network that is not beside it.
        None => remove_report(&dir.join(REPORT))?,
    }
    for (f, v) in &files {
        write_atomic(&dir.join(f), pretty(v).as_bytes())?;
    }
    let (readiness, inputs) = (Readiness::of(&n, &x.p.target), x.p.inputs(&x.patch, &n)?);
    let mut diags = n.graph.blockers.clone();
    diags.extend(n.logical.warnings);
    let mut v = json!({"ok": true, "fingerprint": n.graph.fingerprint(), "operators": n.graph.nodes.len(), "readiness": readiness, "unresolved": readiness.unresolved, "unmodeled": readiness.unmodeled,
        "written": files.iter().map(|f| f.0).collect::<Vec<_>>(), "directory": dir, "diagnostics": diags, "runtime_facts": n.logical.notes, "inputs": inputs});
    if let Some(r) = report {
        v["optimization"] = json!({"level": r.level, "before": r.before, "after": r.after, "applied": r.applied.len(), "statistics": r.statistics, "skipped": r.skipped.len(), "converged": r.converged});
        v["timing"] = json!({"build_ms": total.as_secs_f64() * 1e3, "optimizer_ms": r.elapsed.as_secs_f64() * 1e3});
    }
    Ok(Output::Json(v))
}

#[derive(Args)]
pub(super) struct ExplainArgs {
    /// Logical id such as main/scale1, a code such as E410, or a word such as `component`, `slider` or `:under`. Without one: all words by group
    subject: Option<String>,
    #[arg(long)]
    field: Option<String>,
    /// Source position FILE:LINE:COLUMN
    #[arg(long)]
    at: Option<String>,
    #[arg(long)]
    file: Option<PathBuf>,
}

pub(super) fn explain(c: &Common, a: ExplainArgs) -> Res<Output> {
    if a.subject.is_none() && a.at.is_none() && a.field.is_none() {
        return Ok(Output::Json(json!({"ok": true, "words": tdl::lsp::words::list()})));
    }
    if let Some(m) = a.subject.as_deref().and_then(|s| CODES.iter().find(|c| c.0 == s)) {
        let mut v = json!({"ok": true, "code": m.0, "meaning": m.1});
        if let Some(r) = REPAIRS.iter().find(|r| r.0 == m.0) {
            v["repair"] = json!(r.1);
        }
        return Ok(Output::Json(v));
    }
    if let Some(mut v) = a.subject.as_deref().and_then(tdl::lsp::words::describe) {
        v["ok"] = json!(true);
        return Ok(Output::Json(v));
    }
    let x = Ctx::new(c, a.file.as_deref())?;
    let origins = x.native(a.file.as_deref())?.origins;
    if let Some(at) = a.at {
        let (name, off) = position(&x, &at)?;
        let hit = |s: &Span| (s.file == name || Path::new(&s.file).ends_with(name)) && s.start <= off && off < s.end;
        let here = origins.entries.iter().filter(|o| o.spans.iter().chain(&o.calls).chain(&o.macros).any(hit));
        let rows: Vec<Value> = here.map(|o| origin(&x, o)).collect();
        return Ok(Output::Json(json!({"ok": true, "position": at, "physical": rows})));
    }
    let id = a.subject.ok_or_else(|| {
        Diagnostic::error("E801", "name a logical id, a diagnostic code, a word of the language such as `component` or `:under`, or --at")
    })?;
    let rows: Vec<Value> = origins.find(&id, a.field.as_deref()).into_iter().map(|o| origin(&x, o)).collect();
    let gone: Vec<_> = origins.eliminated.iter().filter(|e| e.0 == id).collect();
    if rows.is_empty() && gone.is_empty() {
        let near = did_you_mean(&id, origins.entries.iter().map(|e| e.physical.as_str()));
        return err("E201", format!("nothing is known about {id}{near}"));
    }
    Ok(Output::Json(json!({"ok": true, "id": id, "origins": rows, "eliminated": gone})))
}

/// File and offset of FILE:LINE:COLUMN.
fn position<'a>(x: &Ctx, at: &'a str) -> Res<(&'a str, usize)> {
    let bad = || Diagnostic::error("E801", "--at needs FILE:LINE:COLUMN");
    let mut parts = at.rsplitn(3, ':');
    let mut number = || parts.next().and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad);
    let (col, line) = (number()?, number()?);
    let name = parts.next().ok_or_else(bad)?;
    let text = read_file(Path::new(name)).or_else(|_| read_file(&x.p.dir.join(name)))?;
    let off = text
        .char_indices()
        .map(|(i, _)| i)
        .find(|i| tdl::syntax::line_col(&text, *i) == (line, col))
        .ok_or_else(|| Diagnostic::error("E801", format!("{name} has no position {line}:{col}")))?;
    Ok((name, off))
}

/// An operator or field with the places in the source that it comes from.
fn origin(x: &Ctx, o: &Origin) -> Value {
    let show = |s: &Span| {
        let text = [PathBuf::from(&s.file), x.p.dir.join(&s.file)].iter().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let (l, col) = tdl::syntax::line_col(&text, s.start);
        json!({"file": s.file, "line": l, "column": col, "start": s.start, "end": s.end, "text": text.get(s.start..s.end)})
    };
    json!({"physical": o.physical, "field": o.field, "logical": o.logical, "passes": o.passes, "inverse": o.inverse.as_deref().unwrap_or("unresolved"),
        "source": o.spans.iter().map(show).collect::<Vec<_>>(), "calls": o.calls.iter().map(show).collect::<Vec<_>>(), "macros": o.macros.iter().map(show).collect::<Vec<_>>()})
}

pub(super) fn lock(c: &Common) -> Res<Output> {
    // The existing lock stays in place until the new one replaces it in one step.
    let o = Options {
        dir: Some(c.project.clone().unwrap_or_else(|| ".".into())),
        schemas: c.schemas.clone(),
        target: c.target.clone(),
        ignore_lock: true,
        ..Options::default()
    };
    Ok(Output::Json(json!({"ok": true, "lock": Project::open(&o)?.write_lock()?})))
}
