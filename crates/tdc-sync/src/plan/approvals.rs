//! What a plan needs a yes for, and what its policy does not allow at all.
use super::{Operation, Plan};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_ir::graph::{CONTROLS, TOX};
use tdc_ir::kernel::own::{Facts, Fate, Origin, fate};
use tdc_schema::controls::{definitions, find};
use tdc_schema::custom::Tox;
use tdc_schema::schema::{Param, Target};
use tdc_syntax::diag::{Diagnostic, Res};

/// End of an approval for a file that TouchDesigner finds on its own computer.
pub(super) const UNCHECKED: &str = "#unchecked";

/// A file runs in TouchDesigner only after somebody said yes to exactly this file. What stands there already has run.
pub(super) fn require_files(p: &mut Plan, live: &Snapshot, t: &Target) {
    let runs = |x: &Object| Tox::read(x.params.get(TOX)?["value"].as_str()?);
    let known: BTreeSet<String> = live.objects.iter().filter(|x| x.logical_id.is_some()).filter_map(runs).map(|f| f.1).collect();
    for (path, sha) in p.loads() {
        if !known.contains(&sha) {
            p.approvals_required.insert(Tox::approval(&path, &sha));
            p.notes.push(format!("{path} is loaded into TouchDesigner for the first time; a .tox may hold code, which runs there then"));
        }
    }
    for (token, what) in p.unchecked(t) {
        p.approvals_required.insert(token);
        p.notes.push(format!(
            "{what} makes TouchDesigner load a file of its own computer, at the latest when the project is opened again. Its content was not checked, and a .tox may hold code, which runs there \
             then. `tdl schema learn FILE.tox` uses a file of the project instead"
        ));
    }
}

/// The policy is enforced on final actions, whatever produced them.
pub fn check_policy(p: &Plan) -> Res<()> {
    if p.policy != "open"
        && let Some(a) = p.approvals_required.iter().find(|a| a.starts_with("load:") && a.ends_with(UNCHECKED))
    {
        return Err(Diagnostic::error("E610", format!("policy `{}` does not allow a file that nobody checked: {a}", p.policy)));
    }
    for op in &p.operations {
        let mut modes: Vec<&str> = vec![];
        let mut text = false;
        match op {
            Operation::CreateNode { params, content, .. } => {
                modes.extend(params.values().filter_map(|v| v["mode"].as_str()));
                text = content.is_some() || params.contains_key(TOX);
            }
            Operation::SetParam { mode, field, .. } => {
                modes.push(mode);
                text = field == TOX;
            }
            Operation::SetContent { .. } => text = true,
            _ => {}
        }
        if p.policy != "open" && modes.contains(&"opaque") {
            let m = format!("policy `{}` does not allow a value in {} that nobody can interpret", p.policy, op.id());
            return Err(Diagnostic::error("E610", m).path(op.id()));
        }
        if p.policy != "open" && python(p, op) {
            let m = format!("policy `{}` does not allow the code that a Python parameter of {} would get", p.policy, op.id());
            return Err(Diagnostic::error("E610", m).path(op.id()));
        }
        let code = modes.iter().any(|m| ["expression", "bind", "opaque"].contains(m));
        if (code && p.policy == "native") || (text && !["declared", "open"].contains(&p.policy.as_str())) {
            return Err(Diagnostic::error("E610", format!("policy `{}` does not allow new code in {}", p.policy, op.id())).path(op.id()));
        }
    }
    Ok(())
}

/// Whether an operation puts code into a Python parameter that the program gave a component, as a value or as a start value.
fn python(p: &Plan, op: &Operation) -> bool {
    let rows: Vec<(&String, &str, &Value)> = match op {
        Operation::CreateNode { params, .. } => {
            params.iter().map(|(k, v)| (k, v["mode"].as_str().unwrap_or_default(), &v["value"])).collect()
        }
        Operation::SetParam { field, mode, after, .. } => vec![(field, mode, after)],
        _ => return false,
    };
    let list = p.result.get(op.id()).and_then(|r| r.get(&format!("par.{CONTROLS}"))).and_then(|v| v["value"].as_str());
    let own = list.map_or(BTreeMap::new(), definitions);
    let is_code = |p: &Param| p.ty == "ParPython";
    rows.into_iter().any(|(k, mode, v)| match k.as_str() {
        CONTROLS => own.values().any(|p| is_code(p) && p.default.as_ref().is_some_and(|d| d.value != "")),
        _ => mode != "default" && *v != json!("") && find(&own, k).is_some_and(is_code),
    })
}

/// What has to be approved about the custom parameters of components, from the facts of the host.
/// `taken` are those whose position the program overwrites now.
pub fn control_approvals(components: &Value, taken: &BTreeSet<(String, String)>) -> Res<Vec<String>> {
    let mut out = vec![];
    for (id, list) in components.as_object().into_iter().flatten() {
        for (name, f) in list.as_object().into_iter().flatten() {
            let mut facts = facts(f);
            facts.survives &= !taken.contains(&(id.clone(), name.clone()));
            out.extend(control_approval(id, name, facts)?);
        }
    }
    Ok(out)
}

fn facts(f: &Value) -> Facts {
    let yes = |k: &str| f[k] == json!(true);
    let origin = match f["origin"].as_str() {
        Some("program") => Origin::Program,
        Some("adopted") => Origin::Adopted,
        _ => Origin::Person,
    };
    Facts {
        exists: yes("exists"),
        origin,
        wanted: yes("wanted"),
        fits: yes("fits"),
        survives: yes("survives"),
        moved: yes("moved"),
        used: f["used"].as_array().is_some_and(|u| !u.is_empty()),
        exported: yes("exported"),
    }
}

fn control_approval(id: &str, name: &str, f: Facts) -> Res<Option<String>> {
    let what = match fate(f) {
        (Fate::Refuse, _) => {
            let m = if f.exported && f.origin == Origin::Program {
                format!(
                    "{id}: a channel export drives the parameter {name}, which has to be made again; the export would be lost, so switch it off first"
                )
            } else {
                format!("{id} has a parameter {name} already, which was made by hand and has another kind; choose another name")
            };
            return Err(Diagnostic::error("E731", m).path(id));
        }
        (Fate::Adopt, _) => "adopt",
        (Fate::Remove, true) => "delete",
        (Fate::Reset | Fate::Remake, true) => "reset",
        _ => return Ok(None),
    };
    Ok(Some(format!("{what}:{id}#{name}")))
}
