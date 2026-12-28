//! `tdl schema learn` for plugins: operators that TouchDesigner has and the catalog lacks.
use super::{LearnArgs, know_approvals, learned, refuse};
use crate::command::context::Ctx;
use crate::command::output::pretty;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdl::client::Client;
use tdl::custom::Learned;
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::learning::Creation;
use tdl::schema::Target;

/// Learns custom operators. TouchDesigner says which classes it has without making one; which of them the catalog lacks. A plugin that the project
/// has already is made without further questions, any other one if somebody names it.
pub(super) fn learn(x: &Ctx, a: &LearnArgs) -> Res<Value> {
    let t = &x.p.target;
    let mut client = x.p.connect()?;
    // On another build the classes that the catalog lacks are no plugins, but operators that nobody knows.
    client.compatible(t)?;
    let (path, mut file) = learned(x)?;
    let (in_use, there) = offered(&mut client, t)?;
    let named = !a.names.is_empty();
    if a.list {
        let row = |n: &String| json!({"class": n, "in_use": in_use.contains(n), "learned": file.classes.contains_key(n)});
        let rows: Vec<Value> = there.iter().filter(|n| !named || a.names.contains(n)).map(row).collect();
        return Ok(json!({"ok": true, "custom": rows, "written": null}));
    }
    let wanted: BTreeSet<String> = if named {
        a.names.iter().cloned().collect()
    } else {
        // What the project learned earlier is no reason to skip a class: the plugin may be newer now.
        there.iter().filter(|n| in_use.contains(*n) || file.classes.contains_key(*n)).cloned().collect()
    };
    know_approvals(&a.approve, wanted.iter())?;
    let rules = x.p.learning()?;
    let rules = rules.creations(t);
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
    let (found, failed) = describe(&mut client, wanted.iter().filter(|n| !risky.contains_key(*n)))?;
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

/// Plugins that the project has already, and all that this TouchDesigner offers. Asking makes none of them.
fn offered(client: &mut Client, t: &Target) -> Res<(BTreeSet<String>, BTreeSet<String>)> {
    let v = client.classes()?;
    let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<BTreeSet<_>>();
    let in_use = names(&v["custom_in_use"]);
    let mut there: BTreeSet<String> = v["families"].as_object().into_iter().flat_map(|f| f.values()).flat_map(names).collect();
    there.extend(in_use.iter().cloned());
    there.retain(|n| t.catalog.classes.get(n).is_none_or(|k| k.is_custom()));
    Ok((in_use, there))
}

/// Descriptions by class, and why others cannot be made. One at a time: a plugin may do anything when it is made, so nobody waits for another
/// one meanwhile.
fn describe<'a>(client: &mut Client, classes: impl Iterator<Item = &'a String>) -> Res<(BTreeMap<String, Learned>, Map<String, Value>)> {
    let (mut found, mut failed) = (BTreeMap::new(), Map::new());
    for n in classes {
        let mut v = client.describe(std::slice::from_ref(n), false)?;
        failed.extend(v["failed"].as_object().cloned().unwrap_or_default());
        let part: BTreeMap<String, Learned> =
            serde_json::from_value(v["classes"].take()).map_err(|e| Diagnostic::error("E701", format!("unusable description: {e}")))?;
        found.extend(part);
    }
    Ok((found, failed))
}
