//! `tdl schema`: what the catalogs say, and which catalogs there are.
use super::args::Common;
use super::context::Ctx;
use super::enrich::outlook;
use super::generate::{GenerateArgs, generate};
use super::learn::{LearnArgs, learn};
use super::output::{Output, did_you_mean};
use super::upgrade::diff;
use clap::Subcommand;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::project::registry;
use tdl::schema::{Catalog, LABEL, Texts};

#[derive(Subcommand)]
pub(super) enum SchemaCmd {
    /// Short list of the parameters, menus and inputs of one or more classes, as text
    Show {
        #[arg(required = true)]
        classes: Vec<String>,
        /// Also describe what every parameter and menu item does, and the parameters of the page that nearly every operator has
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
    /// Find classes by a part of their name, by a parameter with that name, or by what the help says about them
    Find {
        /// One word, or several in quotes that have to stand together in one description
        #[arg(value_name = "WORD")]
        words: String,
        /// Only one family, such as CHOP
        family: Option<String>,
        /// Every operator that mentions it, with every parameter
        #[arg(long)]
        all: bool,
    },
    /// List the catalogs that can be selected
    List,
    /// Ask the running TouchDesigner. For plugins, or for a component in a .tox file of the project: their parameters and connectors, saved in
    /// `custom-operators.json`. For built-in operators: what the catalog leaves open, shown as a difference and with --write saved beside it
    Learn(LearnArgs),
    /// Write the declarations of an installation, or of a copy of its files, as a schema directory. Starts no TouchDesigner; needs Python
    Generate(GenerateArgs),
    /// Where the sources of the catalog disagree about a parameter, and how that is resolved
    Conflicts {
        /// One row for every parameter instead of groups
        #[arg(long)]
        all: bool,
    },
    /// Compare two catalogs, each given as key or file, or the one in use with one other. In a project: also what that means for the program
    Diff {
        /// The older one, or the only one
        from: PathBuf,
        to: Option<PathBuf>,
        /// Leave out the list of all changes
        #[arg(long)]
        brief: bool,
    },
    /// What works for this target, what is only partly known, what contradicts itself and what does not work, by feature
    Audit {
        /// Every parameter where the sources disagree, instead of groups
        #[arg(long)]
        all: bool,
    },
    /// How much the catalog, the adapter and the contracts know: types, menus, defaults, ports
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
        SchemaCmd::Find { words, family, all } => tdl::show::find(&Ctx::new(c, None)?.p.target, &words, family.as_deref(), all),
        SchemaCmd::List => list(c)?,
        SchemaCmd::Learn(a) => learn(c, a)?,
        SchemaCmd::Generate(a) => generate(c, &a)?,
        SchemaCmd::Conflicts { all } => {
            let mut v = Ctx::new(c, None)?.p.target.conflicts(all);
            v["ok"] = json!(true);
            v
        }
        SchemaCmd::Diff { from, to, brief } => diff(c, &from, to.as_deref(), brief)?,
        SchemaCmd::Audit { all } => audit(c, all)?,
        SchemaCmd::Counts => {
            let [catalog, adapters] = [&c.catalog, &c.adapters].map(|p| p.as_ref().map(|p| p.to_string_lossy()));
            let t = registry(c.schemas.as_deref(), &here(c))?.target(catalog.as_deref(), adapters.as_deref())?;
            json!({"ok": true, "key": t.catalog.key(), "target": t.catalog.target(), "counts": t.catalog.counts(), "coverage": t.coverage(), "fingerprint": t.catalog.fingerprint()})
        }
        SchemaCmd::Import { input, out } => import(&input, out)?,
    }))
}

pub(super) fn here(c: &Common) -> PathBuf {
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
    let mut t = Ctx::new(c, None)?.p.target;
    let k = t.catalog.classes.get(class).ok_or_else(|| {
        let near = did_you_mean(class, t.catalog.classes.keys().map(String::as_str));
        Diagnostic::error("E301", format!("no class {class} in {}{}", t.catalog.target(), near))
    })?;
    let mut head = json!({"class": class, "target": t.catalog.target(), "capability": t.adapters.capability(class), "contract": t.adapters.classes.get(class),
        "live_status": t.adapters.live_status, "unknown_metadata": t.catalog.unknown_metadata});
    if let Some(why) = &t.texts().problem {
        head["note"] = json!(why);
    }
    let Some(p) = param else {
        let (own, x) = (t.host_class(class), t.texts());
        let help = json!({"label": x.class(own).label, "about": x.class(own).about, "inputs": x.inputs(own).collect::<BTreeMap<_, _>>()});
        let mut v = json!({"ok": true, "about": head, "help": help, "can_be_created": t.creates(class), "declared": k});
        // Their names are enough here. With a name the command shows one of them.
        if !k.hidden.is_empty() {
            v["declared"]["hidden"] = json!(k.hidden.keys().collect::<Vec<_>>());
        }
        return Ok(v);
    };
    let shown = k.params.contains_key(p);
    if !shown && k.hidden.contains_key(p) {
        // Everything below works for it as for the others.
        let mut c = t.catalog.clone();
        let k = c.classes.get_mut(class).expect("found above");
        let mut hidden = std::mem::take(&mut k.hidden);
        k.params.append(&mut hidden);
        t = t.with_catalog(c);
    }
    let k = &t.catalog.classes[class];
    let x = k.params.get(p).ok_or_else(|| {
        let near = did_you_mean(p, k.params.keys().map(String::as_str));
        Diagnostic::error("E302", format!("{class} has no parameter {p}{}", near))
    })?;
    let mut status = t.status(class, x);
    status["programs_can_set_it"] = json!(shown);
    let items: BTreeMap<&String, &str> =
        x.menu.iter().flat_map(|m| &m.values).map(|v| (v, t.told_item(class, p, v))).filter(|i| !i.1.is_empty()).collect();
    let told = t.told(class, p);
    let help = json!({"label": told.label, "about": told.about, "items": items});
    Ok(
        json!({"ok": true, "about": head, "param": p, "help": help, "kind": format!("{:?}", t.kind(class, p)), "declared": x, "status": status,
            "default": x.default.as_ref().map_or(json!("unknown"), |d| json!(d)), "takes": t.reference(class, p), "states": t.states(class, p, x), "findings": t.findings_of(class, p, x)}),
    )
}

fn audit(c: &Common, all: bool) -> Res<Value> {
    let p = Ctx::unlocked(c)?.p;
    let mut v = p.target.audit(all);
    v["ok"] = json!(true);
    v["learning"] = outlook(&p)?;
    if p.dir.join("tdl.toml").is_file() {
        v["lock"] = json!(p.locked()?);
    }
    Ok(v)
}

fn list(c: &Common) -> Res<Value> {
    let r = registry(c.schemas.as_deref(), &here(c))?;
    let rows = r.keys()?.into_iter().map(|k| {
        let x = r.catalog(Some(&k))?;
        let mut v = json!({"key": k, "build": x.build, "platform": x.platform, "default": k == r.default_key(), "counts": x.counts(), "fingerprint": x.fingerprint()});
        if let Some(says) = x.provenance.get(LABEL) {
            v["label"] = json!(says);
        }
        Ok(v)
    });
    Ok(json!({"ok": true, "directory": r.dir, "catalogs": rows.collect::<Res<Vec<_>>>()?}))
}

fn import(input: &Path, out: PathBuf) -> Res<Value> {
    let raw = std::fs::read(input).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", input.display())))?;
    let (cat, texts) = Catalog::import_with_texts(&raw, false)?;
    let out = if out.is_dir() { out.join(format!("td-{}.json", cat.key())) } else { out };
    write_atomic(&out, cat.to_json().as_bytes())?;
    write_atomic(&Texts::beside(&out), texts.to_json().as_bytes())?;
    Ok(json!({"ok": true, "key": cat.key(), "written": out, "counts": cat.counts(), "fingerprint": cat.fingerprint()}))
}
