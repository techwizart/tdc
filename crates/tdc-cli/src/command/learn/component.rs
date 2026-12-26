//! `tdl schema learn FILE.tox`: the public side of a component from a file.
use super::learned;
use crate::command::context::Ctx;
use crate::command::output::pretty;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::custom::{Custom, FORMAT2, Told, Tox, class_name};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::lower::{Assets, Dir, Level};

/// Learns the public side of a component in a .tox file. TouchDesigner has to load it for that, so somebody has to say yes first.
pub(super) fn learn(x: &Ctx, file: &str, name: Option<String>, approve: &[String]) -> Res<Value> {
    let (place, mut all) = learned(x)?;
    let (data, sha) = permitted(x, file)?;
    let name = component_name(x, &all, file, name)?;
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
