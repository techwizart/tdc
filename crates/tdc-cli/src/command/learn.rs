//! `tdl schema learn`: asks the running TouchDesigner for operators that no catalog has, and keeps the answers in the project. Operators that
//! the catalog has are the subject of `enrich.rs`.
use super::args::Common;
use super::context::Ctx;
use super::enrich::enrich;
use super::output::pretty;
use clap::Args;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use tdl::custom::{Custom, FORMAT, FORMAT2, Learned, Told, Tox, class_name};
use tdl::diag::{Diagnostic, Res, err};
use tdl::journal::write_atomic;
use tdl::lower::{Assets, Dir, Level};
use tdl::project::{CUSTOM, read_file};
use tdl::resolve::Creation;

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
        [one] if file(one) && !a.list => learn_tox(c, one, a.name, &a.approve),
        v if v.iter().any(file) => err("E801", "learn one .tox file at a time, without other names and without --list"),
        _ if a.name.is_some() => err("E801", "`--as` belongs to a .tox file"),
        _ => learn_classes(&Ctx::learning(c)?, &a),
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

/// Learns the public side of a component in a .tox file. TouchDesigner has to load it for that, so somebody has to say yes first.
fn learn_tox(c: &Common, file: &str, name: Option<String>, approve: &[String]) -> Res<Value> {
    let x = Ctx::learning(c)?;
    let (place, mut all) = learned(&x)?;
    let (data, sha) = permitted(&x, file)?;
    let name = component_name(&x, &all, file, name)?;
    let token = Tox::approval(file, &sha);
    if !approve.contains(&token) {
        let m =
            format!("TouchDesigner has to load {file} to describe it, and a .tox may hold code, which runs there then. Nothing was sent");
        return Err(Diagnostic::error("E731", m).fix(format!("tdl schema learn '{file}' --approve '{token}'"), None));
    }
    let mut client = x.p.connect()?;
    client.compatible(&x.p.target)?;
    client.asset(file, &data)?;
    let v = client.component(file, &sha, &token)?;
    let build = x.p.target.catalog.build.clone();
    let part = |k: &str| v[k].clone();
    let one: Tox =
        serde_json::from_value(json!({"path": file, "sha256": sha, "build": build, "class": part("class"), "inputs": part("inputs"),
        "outputs": part("outputs"), "interface": part("interface")}))
        .map_err(|e| Diagnostic::error("E701", format!("the host described {file} in an unknown way: {e}")))?;
    let old = all.components.insert(name.clone(), one.clone());
    if all.classes.is_empty() {
        all.build = build;
    }
    // Only a file that a project can open is written.
    all.format = FORMAT2.into();
    tdl::custom::check(&all, &x.p.target)?;
    write_atomic(&place, pretty(&all).as_bytes())?;
    let now = &one.interface.params;
    let mut out = json!({"ok": true, "component": name, "file": file, "sha256": sha, "class": one.class, "inputs": one.inputs, "outputs": one.outputs,
        "parameters": now.keys().collect::<Vec<_>>(), "written": place});
    if let Some(was) = old {
        out["changes"] = changes(&was.interface.params, now);
    }
    Ok(out)
}

/// The file and its hash, if the policy of the project lets a program use it.
fn permitted(x: &Ctx, file: &str) -> Res<(Vec<u8>, String)> {
    let policy = &x.p.manifest.policy;
    let rule = policy.assets.iter().find(|r| r.path == file);
    if policy.level < Level::Declared || rule.is_none() && policy.level != Level::Open {
        return err("E610", format!("the policy of the project does not permit {file:?}; see `policy` in tdl.toml"));
    }
    let data = Dir(x.p.dir.clone()).bytes(file)?;
    let data = data.ok_or_else(|| Diagnostic::error("E104", format!("{file:?} does not exist in {}", x.p.dir.display())))?;
    let sha = tdl::canon::sha256_hex(&data);
    if let Some(h) = rule.and_then(|r| r.sha256.as_ref()).filter(|h| **h != sha) {
        return Err(Diagnostic::error("E610", format!("{file:?} differs from the hash pinned in the manifest")).types(h, sha));
    }
    Ok((data, sha))
}

/// Name of the component in programs. A file keeps the name that it has, and no other operator may have it.
fn component_name(x: &Ctx, all: &Custom, file: &str, wish: Option<String>) -> Res<String> {
    let known = all.components.iter().find(|k| k.1.path == file).map(|k| k.0);
    let name = match wish {
        Some(n) if n.ends_with("COMP") => n,
        Some(n) => n + "COMP",
        None => known.cloned().unwrap_or_else(|| class_name(file)),
    };
    let own = all.components.get(&name);
    let taken = x.p.target.catalog.classes.contains_key(&name) && own.is_none() || all.classes.contains_key(&name);
    if !tdl::graph::valid_name(&name) || x.p.target.adapters.code.runs_code(&name) || taken {
        return err(
            "E801",
            format!("{name} cannot be the name of this component, or an operator has it; choose another one with `--as NAME`"),
        );
    }
    if let Some(k) = own.filter(|k| k.path != file) {
        return err("E801", format!("{name} is the component from {}; choose another name with `--as NAME`", k.path));
    }
    if let Some(k) = known.filter(|k| **k != name) {
        return err(
            "E801",
            format!(
                "{file} is {k} already. Under another name TouchDesigner would get other components; put a copy of the file under another path for that"
            ),
        );
    }
    Ok(name)
}

/// Parameters that differ from what was learned before.
fn changes(was: &BTreeMap<String, Told>, now: &BTreeMap<String, Told>) -> Value {
    let added: Vec<&String> = now.keys().filter(|k| !was.contains_key(*k)).collect();
    let removed: Vec<&String> = was.keys().filter(|k| !now.contains_key(*k)).collect();
    let other: Vec<&String> = now.iter().filter(|(k, n)| was.get(*k).is_some_and(|w| w.ty != n.ty)).map(|x| x.0).collect();
    json!({"added": added, "removed": removed, "another_kind": other})
}

/// Learns custom operators. TouchDesigner says which classes it has without making one; which of them the catalog lacks. A plugin that the project
/// has already is made without further questions, any other one if somebody names it.
fn learn_classes(x: &Ctx, a: &LearnArgs) -> Res<Value> {
    let t = &x.p.target;
    let mut client = x.p.connect()?;
    // On another build the classes that the catalog lacks are no plugins, but operators that nobody knows.
    client.compatible(t)?;
    let (path, mut file) = learned(x)?;
    let builtin = |n: &str| t.catalog.classes.get(n).is_some_and(|k| !k.is_custom());
    let v = client.classes()?;
    let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<BTreeSet<_>>();
    let in_use = names(&v["custom_in_use"]);
    let mut there: BTreeSet<String> = v["families"].as_object().into_iter().flat_map(|f| f.values()).flat_map(names).collect();
    there.extend(in_use.iter().cloned());
    there.retain(|n| !builtin(n));
    let named = !a.names.is_empty();
    if a.list {
        there.retain(|n| !named || a.names.contains(n));
        let row = |n: &String| json!({"class": n, "in_use": in_use.contains(n), "learned": file.classes.contains_key(n)});
        return Ok(json!({"ok": true, "custom": there.iter().map(row).collect::<Vec<_>>(), "written": null}));
    }
    let wanted: BTreeSet<String> = if named {
        a.names.iter().cloned().collect()
    } else {
        // What the project learned earlier is no reason to skip a class: the plugin may be newer now.
        there.iter().filter(|n| in_use.contains(*n) || file.classes.contains_key(*n)).cloned().collect()
    };
    if let Some(bad) = a.approve.iter().find(|y| !wanted.iter().any(|n| Creation::approval(n) == **y)) {
        return err("E801", format!("{bad:?} approves nothing here; it looks like `create:CLASS`"));
    }
    let rules = t.creations();
    let risky: BTreeMap<String, String> = wanted
        .iter()
        .filter(|n| !a.approve.contains(&Creation::approval(n)))
        .filter_map(|n| match rules.get(n.as_str()) {
            Some(Creation::Risky(why)) => Some((n.clone(), why.join("; "))),
            _ => None,
        })
        .collect();
    if named {
        refuse(&a.names, &risky)?;
    }
    let mut found: BTreeMap<String, Learned> = BTreeMap::new();
    let mut failed = serde_json::Map::new();
    // One at a time: a plugin may do anything when it is made, so nobody waits for another one meanwhile.
    for n in wanted.iter().filter(|n| !risky.contains_key(*n)) {
        let mut v = client.describe(std::slice::from_ref(n), false)?;
        failed.extend(v["failed"].as_object().cloned().unwrap_or_default());
        let part: BTreeMap<String, Learned> =
            serde_json::from_value(v["classes"].take()).map_err(|e| Diagnostic::error("E701", format!("unusable description: {e}")))?;
        found.extend(part);
    }
    if named && let Some((_, why)) = failed.iter().next() {
        return err("E301", why.as_str().unwrap_or("the class cannot be created").to_string());
    }
    let row = |(n, k): (&String, &Learned)| json!({"class": n, "label": k.label, "family": k.family, "parameters": k.params.len(), "inputs": [k.min_inputs, k.max_inputs]});
    let rows: Vec<Value> = found.iter().map(row).collect();
    let mut out = json!({"ok": true, "learned": rows, "failed": failed, "written": null});
    let others: Vec<&String> = there.iter().filter(|n| !wanted.contains(*n)).collect();
    if !(named || others.is_empty() && risky.is_empty()) {
        out["by_name"] = json!(others);
        out["needs_approval"] = json!(risky);
        let yes = risky.keys().map(|n| format!(" {n} --approve {}", Creation::approval(n)));
        let all: String = others.iter().map(|n| format!(" {n}")).chain(yes).collect();
        out["next"] = json!(format!("the project does not use the others yet; to make one of each and describe it: tdl schema learn{all}"));
    }
    if !found.is_empty() {
        file.build = t.catalog.build.clone();
        file.classes.extend(found);
        write_atomic(&path, pretty(&file).as_bytes())?;
        out["written"] = json!(path);
    }
    Ok(out)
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
