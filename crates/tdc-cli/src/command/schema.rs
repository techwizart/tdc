//! `tdl schema`: what the catalogs say, and which catalogs there are.
use super::args::Common;
use super::context::Ctx;
use super::learn::learn;
use super::output::{Output, did_you_mean};
use clap::Subcommand;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tdl::diag::{Diagnostic, Res, err};
use tdl::journal::write_atomic;
use tdl::project::{load_target, registry};
use tdl::schema::Catalog;

#[derive(Subcommand)]
pub(super) enum SchemaCmd {
    /// Short list of the parameters, menus and inputs of one or more classes, as text
    Show {
        #[arg(required = true)]
        classes: Vec<String>,
        /// Also describe the parameters of the page that nearly every operator has
        #[arg(long)]
        all: bool,
    },
    /// Show a class, or one parameter with its evidence
    Inspect {
        class: String,
        param: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Find classes by a part of their name, or by a parameter with that name
    Find {
        word: String,
        /// Only one family, such as CHOP
        family: Option<String>,
    },
    /// List the catalogs that can be selected
    List,
    /// Ask the running TouchDesigner for custom operators (plugins), or for the parameters and connectors of a component in a .tox file of the
    /// project, and save them in `custom-operators.json`
    Learn {
        /// Classes, such as `wave2CHOP`, or one file, such as `parts/pulse.tox`. Default: every custom operator that is installed
        names: Vec<String>,
        /// Name of the component from a file in a program. Default: the name of the file, such as `pulseCOMP`
        #[arg(long = "as")]
        name: Option<String>,
        /// Permission to load this file into TouchDesigner, where its code may run
        #[arg(long)]
        approve: Vec<String>,
        /// Only show what is there
        #[arg(long)]
        list: bool,
    },
    /// Where the sources of the catalog disagree about a parameter, and how that is resolved
    Conflicts {
        /// One row for every parameter instead of groups
        #[arg(long)]
        all: bool,
    },
    /// Compare two catalogs, each given as key or file
    Diff {
        from: PathBuf,
        to: PathBuf,
    },
    Counts,
    /// Normalize the output of the offline extractor. An existing directory gets `td-KEY.json`
    Import {
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

pub(super) fn schema(c: &Common, cmd: SchemaCmd) -> Res<Output> {
    Ok(Output::Json(match cmd {
        SchemaCmd::Show { classes, all } => return show(c, &classes, all),
        SchemaCmd::Inspect { class, param, json: _ } => inspect(c, &class, param.as_deref())?,
        SchemaCmd::Find { word, family } => find(c, &word, family.as_deref())?,
        SchemaCmd::List => list(c)?,
        SchemaCmd::Learn { names, name, approve, list } => learn(c, names, name, &approve, list)?,
        SchemaCmd::Conflicts { all } => {
            let mut v = Ctx::new(c, None)?.p.target.conflicts(all);
            v["ok"] = json!(true);
            v
        }
        SchemaCmd::Diff { from, to } => {
            let load = |p: &Path| match p.to_string_lossy() {
                v if tdl::registry::is_path(&v) => Catalog::load(p),
                v => registry(c.schemas.as_deref(), &here(c))?.catalog(Some(&v)),
            };
            let d = tdl::schema::diff(&load(&from)?, &load(&to)?);
            json!({"ok": true, "diff": d})
        }
        SchemaCmd::Counts => {
            let t = load_target(c.schemas.as_deref(), &here(c), c.catalog.as_deref(), c.adapters.as_deref())?;
            json!({"ok": true, "key": t.catalog.key(), "target": t.catalog.target(), "counts": t.catalog.counts(), "fingerprint": t.catalog.fingerprint()})
        }
        SchemaCmd::Import { input, out } => import(&input, out)?,
    }))
}

fn here(c: &Common) -> PathBuf {
    c.project.clone().unwrap_or_else(|| ".".into())
}

fn show(c: &Common, classes: &[String], all: bool) -> Res<Output> {
    let (text, good) = tdl::show::show(&Ctx::new(c, None)?.p.target, classes, all);
    if !good && classes.len() == 1 {
        return err("E301", text.trim());
    }
    Ok(Output::Raw(text))
}

fn inspect(c: &Common, class: &str, param: Option<&str>) -> Res<Value> {
    let t = Ctx::new(c, None)?.p.target;
    let k = t.catalog.classes.get(class).ok_or_else(|| {
        let near = did_you_mean(class, t.catalog.classes.keys().map(String::as_str));
        Diagnostic::error("E301", format!("no class {class} in {}{}", t.catalog.target(), near))
    })?;
    let head = json!({"class": class, "target": t.catalog.target(), "capability": t.adapters.capability(class), "contract": t.adapters.classes.get(class),
        "live_status": t.adapters.live_status, "unknown_metadata": t.catalog.unknown_metadata});
    let Some(p) = param else { return Ok(json!({"ok": true, "about": head, "declared": k})) };
    let x = k.params.get(p).ok_or_else(|| {
        let near = did_you_mean(p, k.params.keys().map(String::as_str));
        Diagnostic::error("E302", format!("{class} has no parameter {p}{}", near))
    })?;
    Ok(
        json!({"ok": true, "about": head, "param": p, "kind": format!("{:?}", t.kind(class, p)), "declared": x, "takes": t.reference(class, p), "findings": t.findings_of(class, p, x)}),
    )
}

fn find(c: &Common, word: &str, family: Option<&str>) -> Res<Value> {
    let t = Ctx::new(c, None)?.p.target;
    let (word, family) = (word.to_lowercase(), family.map(str::to_uppercase));
    let hit = |s: &str| s.to_lowercase().contains(&word);
    let of = t.catalog.classes.iter().filter(|(_, k)| family.as_ref().is_none_or(|f| k.family == *f));
    let (named, rest): (Vec<_>, Vec<_>) = of.partition(|(n, _)| hit(n));
    let by: BTreeMap<&String, Vec<&String>> =
        rest.iter().map(|(n, k)| (*n, k.params.keys().filter(|p| hit(p)).collect::<Vec<_>>())).filter(|r| !r.1.is_empty()).collect();
    Ok(json!({"ok": true, "classes": named.iter().map(|r| r.0).collect::<Vec<_>>(), "with_parameter": by}))
}

fn list(c: &Common) -> Res<Value> {
    let r = registry(c.schemas.as_deref(), &here(c))?;
    let rows = r.keys()?.into_iter().map(|k| {
        let x = r.catalog(Some(&k))?;
        Ok(json!({"key": k, "build": x.build, "platform": x.platform, "default": k == r.default_key(), "counts": x.counts(), "fingerprint": x.fingerprint()}))
    });
    Ok(json!({"ok": true, "directory": r.dir, "catalogs": rows.collect::<Res<Vec<_>>>()?}))
}

fn import(input: &Path, out: PathBuf) -> Res<Value> {
    let raw = std::fs::read(input).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", input.display())))?;
    let cat = Catalog::import(&raw)?;
    let out = if out.is_dir() { out.join(format!("td-{}.json", cat.key())) } else { out };
    write_atomic(&out, cat.to_json().as_bytes())?;
    Ok(json!({"ok": true, "key": cat.key(), "written": out, "counts": cat.counts(), "fingerprint": cat.fingerprint()}))
}
