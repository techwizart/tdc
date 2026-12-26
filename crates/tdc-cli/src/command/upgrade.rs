//! `tdl schema diff`: two catalogs side by side, and what the difference means for the program of the project.
use super::args::Common;
use super::schema::here;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tdl::compiler::Native;
use tdl::diag::{Diagnostic, Res};
use tdl::graph::Driver;
use tdl::project::{Options, Project, registry};
use tdl::registry::is_path;
use tdl::schema::{Catalog, Target};

/// Compares `one` with `two`, or the declarations in use with `one`.
pub(super) fn diff(c: &Common, one: &Path, two: Option<&Path>, brief: bool) -> Res<Value> {
    let (from, to) = two.map_or((None, one), |t| (Some(one), t));
    let load = |p: &Path| match p.to_string_lossy() {
        v if is_path(&v) => Catalog::load(p),
        v => registry(c.schemas.as_deref(), &here(c))?.catalog(Some(&v)),
    };
    let project = |catalog: Option<PathBuf>| {
        Project::open(&Options {
            dir: c.project.clone(),
            schemas: c.schemas.clone(),
            target: c.target.clone(),
            catalog,
            adapters: c.adapters.clone(),
            // The question is what another catalog would do, before anybody locks it.
            ignore_lock: true,
            learning: false,
        })
    };
    let old = from.map(Path::to_path_buf).or_else(|| c.catalog.clone());
    let a = match &old {
        Some(p) => load(p)?,
        None => project(None)?.target.into_parts().0,
    };
    let b = load(to)?;
    let mut d = tdl::schema::diff(&a, &b);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for x in d["changes"].as_array().into_iter().flatten() {
        *kinds.entry(x["change"].as_str().unwrap_or_default().into()).or_default() += 1;
    }
    d["counts"] = json!({"added_classes": length(&d["added_classes"]), "removed_classes": length(&d["removed_classes"]), "changes": kinds});
    let mut out = json!({"ok": true});
    if let Ok(p) = project(old)
        && p.dir.join("tdl.toml").is_file()
        && let Ok((file, text)) = p.source(None)
    {
        let patch = c.patch.as_deref().unwrap_or(&p.manifest.project.patch);
        let build = |p: &Project| p.native_without_baseline(&file, &text, patch);
        let new = project(Some(to.to_path_buf()));
        let after = match &new {
            Ok(q) => build(q),
            Err(d) => Err(d.clone()),
        };
        out["program"] = program(&p.target, new.ok().as_ref().map(|q| &q.target), &d, build(&p), after);
        out["program"]["file"] = json!(file);
    }
    if brief && let Some(m) = d.as_object_mut() {
        m.remove("changes");
    }
    out["diff"] = d;
    Ok(out)
}

fn length(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

/// What the compiler says with both, and the changes that concern an operator of the network.
fn program(a: &Target, b: Option<&Target>, d: &Value, before: Res<Native>, after: Res<Native>) -> Value {
    let said = |r: &Res<Native>| -> Vec<Diagnostic> {
        match r {
            Ok(n) => n.logical.warnings.iter().chain(&n.graph.blockers).cloned().collect(),
            Err(e) => vec![(**e).clone()],
        }
    };
    let (old, new) = (said(&before), said(&after));
    let other = |x: &[Diagnostic], y: &[Diagnostic]| -> Vec<Diagnostic> {
        let known: BTreeSet<_> = y.iter().map(|d| (&d.code, &d.message)).collect();
        x.iter().filter(|d| !known.contains(&(&d.code, &d.message))).cloned().collect()
    };
    let network = match (&before, &after) {
        (Ok(x), Ok(y)) if json!([x.graph.nodes, x.graph.externals]) == json!([y.graph.nodes, y.graph.externals]) => "the same",
        (Ok(_), Ok(_)) => "another one; `tdl plan` shows the difference after `tdl lock`",
        (Ok(_), Err(_)) => "the program does not compile with the new declarations",
        (Err(_), Ok(_)) => "the program compiles only with the new declarations",
        (Err(_), Err(_)) => "the program compiles with neither",
    };
    json!({"network": network, "new_diagnostics": other(&new, &old), "gone_diagnostics": codes(&other(&old, &new)),
        "touched": before.or(after).map_or(vec![], |n| touched(a, b, d, &n))})
}

fn codes(all: &[Diagnostic]) -> BTreeMap<&str, usize> {
    let mut out = BTreeMap::new();
    all.iter().for_each(|d| *out.entry(d.code.as_str()).or_default() += 1);
    out
}

/// Changes of classes and parameters that the network has. New parameters and new items touch no program.
fn touched(a: &Target, b: Option<&Target>, d: &Value, n: &Native) -> Vec<Value> {
    let mut used: BTreeMap<&str, BTreeMap<String, Vec<&Value>>> = BTreeMap::new();
    for x in &n.graph.nodes {
        let class = used.entry(&x.class).or_default();
        for (p, driver) in &x.params {
            // A later block of a sequence changes with the first one, which is the one that the catalog lists.
            let first = a.catalog.classes.get(&x.class).and_then(|k| k.params.block(p)).map_or(p.clone(), |b| b.first);
            let values = class.entry(first).or_default();
            if let Driver::Constant { value } = driver {
                values.push(value);
            }
        }
    }
    let gone = d["removed_classes"].as_array().into_iter().flatten().filter(|c| c.as_str().is_some_and(|c| used.contains_key(c)));
    let mut out: Vec<Value> = gone.map(|c| json!({"class": c, "change": "removed"})).collect();
    for x in d["changes"].as_array().into_iter().flatten() {
        let class = x["class"].as_str().unwrap_or_default();
        let Some(params) = used.get(class) else { continue };
        let Some(p) = x["param"].as_str() else {
            if x["change"] == "lineage" {
                out.push(x.clone());
            }
            continue;
        };
        let Some(values) = params.get(p).filter(|_| x["change"] != "added") else { continue };
        if x["change"] != "menu" {
            let mut row = x.clone();
            // A parameter with the same label is most likely the same one under a new name.
            if let Some(now) = b.filter(|_| x["change"] == "removed").and_then(|b| b.labelled(class, a.told(class, p).label)) {
                row["perhaps_now"] = json!(now);
            }
            out.push(row);
            continue;
        }
        let has = |side: &str, v: &Value| x[side]["values"].as_array().is_some_and(|m| m.contains(v));
        let lost: Vec<&&Value> = values.iter().filter(|v| has("before", v) && !has("after", v)).collect();
        if !lost.is_empty() {
            out.push(json!({"class": x["class"], "param": p, "change": "menu", "no_longer_listed": lost}));
        }
    }
    out
}
