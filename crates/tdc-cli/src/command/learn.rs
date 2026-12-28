//! `tdl schema learn`: asks the running TouchDesigner for operators that no catalog has, and keeps the answers in the project. Operators that
//! the catalog has are the subject of `enrich.rs`.
mod component;
mod plugins;

use super::args::Common;
use super::context::Ctx;
use super::enrich::enrich;
use clap::Args;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tdl::custom::{Custom, FORMAT};
use tdl::diag::{Diagnostic, Res, err};
use tdl::learning::Creation;
use tdl::project::{CUSTOM, read_file};

#[derive(Args, Default)]
pub(super) struct LearnArgs {
    /// Operators such as `mathCHOP`, plugins such as `wave2CHOP`, or one file, such as `parts/pulse.tox`. Default: every plugin that the
    /// TouchDesigner project uses, and those learned before
    pub(super) names: Vec<String>,
    /// Built-in operators of which the catalog leaves something open, as `tdl schema audit` counts it
    #[arg(long, conflicts_with = "names")]
    pub(super) missing: bool,
    /// Built-in operators in the network of the program
    #[arg(long, conflicts_with_all = ["names", "missing"])]
    pub(super) project_used: bool,
    /// All built-in operators
    #[arg(long, conflicts_with_all = ["names", "missing", "project_used"])]
    pub(super) all: bool,
    /// Take the answers about built-in operators into use: write them beside the catalog. Without it they are only shown
    #[arg(long)]
    pub(super) write: bool,
    /// Ask again for built-in operators that were answered before
    #[arg(long)]
    pub(super) again: bool,
    /// Leave out the list of all changes
    #[arg(long)]
    pub(super) brief: bool,
    /// Name of the component from a file in a program. Default: the name of the file, such as `pulseCOMP`
    #[arg(long = "as")]
    pub(super) name: Option<String>,
    /// Permission to load this file into TouchDesigner, where its code may run, or to make an operator that may open a device, use the
    /// network, read files or run code. The message that asks for it has the exact text
    #[arg(long)]
    pub(super) approve: Vec<String>,
    /// Make no operator and write nothing. For built-in operators: which would be asked for, without asking TouchDesigner. For plugins:
    /// the names that TouchDesigner has, so it is asked for those
    #[arg(long)]
    pub(super) list: bool,
}

pub(super) fn learn(c: &Common, a: LearnArgs) -> Res<Value> {
    let file = |n: &String| n.to_ascii_lowercase().ends_with(".tox");
    let many = a.missing || a.project_used || a.all;
    if !a.names.iter().any(file) && a.name.is_none() {
        let x = Ctx::learning(c)?;
        let builtin = |n: &String| x.p.target.catalog.classes.get(n).is_some_and(|k| !k.is_custom());
        if many || a.names.iter().any(builtin) {
            return enrich(&x, &a);
        }
    }
    if many || a.write || a.again || a.brief {
        return err("E801", "`--missing`, `--project-used`, `--all`, `--write`, `--again` and `--brief` belong to built-in operators");
    }
    match &a.names[..] {
        [one] if file(one) && !a.list => component::learn(&Ctx::learning(c)?, one, a.name, &a.approve),
        v if v.iter().any(file) => err("E801", "learn one .tox file at a time, without other names and without --list"),
        _ if a.name.is_some() => err("E801", "`--as` belongs to a .tox file"),
        _ => plugins::learn(&Ctx::learning(c)?, &a),
    }
}

/// Where the project keeps what it has learned, and what is there so far.
fn learned(x: &Ctx) -> Res<(PathBuf, Custom)> {
    let path = x.p.dir.join(CUSTOM);
    let known = if path.is_file() {
        Custom::parse(&read_file(&path)?)?
    } else {
        Custom { format: FORMAT.into(), build: String::new(), classes: BTreeMap::new(), components: BTreeMap::new() }
    };
    Ok((path, known))
}

/// Refuses an approval that belongs to none of the classes, because it is most likely a slip.
pub(super) fn know_approvals<'a>(approve: &[String], classes: impl Iterator<Item = &'a String> + Clone) -> Res<()> {
    match approve.iter().find(|a| !classes.clone().any(|n| Creation::approval(n) == **a)) {
        Some(bad) => err("E801", format!("{bad:?} approves nothing here; it looks like `create:CLASS`")),
        None => Ok(()),
    }
}

/// Stops before anything is sent if somebody named an operator that may do more than stand there.
pub(super) fn refuse(names: &[String], risky: &BTreeMap<String, String>) -> Res<()> {
    if risky.is_empty() {
        return Ok(());
    }
    let why: Vec<String> = risky.iter().map(|(n, w)| format!("{n}: {w}")).collect();
    let m =
        format!("a throw-away operator never cooks, but these may do something as soon as they exist: {}. None was made", why.join(". "));
    let yes: Vec<String> = risky.keys().map(|n| format!("--approve {}", Creation::approval(n))).collect();
    Err(Diagnostic::error("E731", m).fix(format!("tdl schema learn {} {}", names.join(" "), yes.join(" ")), None))
}
