//! Modeled application of a plan to a snapshot. This is a model of a host, not evidence about TouchDesigner.
use super::{Operation, Plan, join, observed};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_backend::snapshot::{Object, Snapshot, owner_tag, physical_at};
use tdc_ir::graph::{EXTERNAL, Wire, relative};
use tdc_schema::canon::canonical;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// Operator names after the whole batch, so that references may point forward.
pub fn names_after(s: &Snapshot, ops: &[Operation]) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, String> = s.objects.iter().filter_map(|o| Some((o.logical_id.clone()?, o.name.clone()))).collect();
    for op in ops {
        match op {
            Operation::AdoptNode { id, name, .. }
            | Operation::CreateNode { id, name, .. }
            | Operation::RenameNode { id, after: name, .. } => {
                m.insert(id.clone(), name.clone());
            }
            _ => {}
        }
    }
    m
}

/// Modeled effect of one operation. This is a model of a host, not evidence about TouchDesigner.
pub fn apply_one(s: &mut Snapshot, op: &Operation, names: &BTreeMap<String, String>, handle: &str, t: &Target) -> Res<()> {
    let name = |id: &str| id.strip_prefix(EXTERNAL).map_or_else(|| names.get(id).cloned().unwrap_or_else(|| id.into()), str::to_string);
    let wire = |v: &Value| json!(Wire::read(v).map(|w| Wire { src: name(&w.src), ..w }));
    if let Operation::CreateNode { id, name: n, expected_type, position, inputs, params, content } = op {
        if s.object(n).is_some() {
            return Err(Diagnostic::error("E731", format!("operator {n} already exists")));
        }
        s.objects.push(Object {
            name: n.clone(),
            class: expected_type.clone(),
            handle: Some(handle.into()),
            owner: Some(owner_tag(&s.project)),
            logical_id: Some(id.clone()),
            inputs: inputs.iter().map(wire).collect(),
            params: params.iter().map(|(k, v)| (k.clone(), physical_at(n, v, &name))).collect(),
            defaults_observed: true,
            content: content.clone(),
            consumers: Some(vec![]),
            position: Some([position[0] as f64, position[1] as f64]),
            ..Object::default()
        });
        return Ok(());
    }
    if let Operation::AdoptNode { id, name, expected_type, handle } = op {
        let same =
            s.object(name).is_some_and(|o| o.class == *expected_type && o.handle == *handle && s.by_logical(o).is_none_or(|i| i == id));
        if !same {
            return Err(Diagnostic::error("E712", format!("{name} is not the operator that was to be taken over")));
        }
        *s = s.claim(&[(id.clone(), name.clone())]);
        return Ok(());
    }
    let i = locate(s, op, t)?;
    let o = &mut s.objects[i];
    match op {
        Operation::AdoptNode { .. } | Operation::CreateNode { .. } => {}
        Operation::SetParam { field, mode, .. } if mode == "default" => {
            o.params.remove(field);
        }
        Operation::SetParam { field, mode, after, .. } => {
            let v = physical_at(&o.name, &join(mode, after), &name);
            o.params.insert(field.clone(), v);
            o.evaluated.remove(field);
        }
        Operation::SetInput { slot, after, .. } => {
            if o.inputs.len() <= *slot {
                o.inputs.resize(*slot + 1, Value::Null);
            }
            o.inputs[*slot] = wire(after);
            while o.inputs.last().is_some_and(Value::is_null) {
                o.inputs.pop();
            }
        }
        Operation::SetContent { after, .. } => o.content = Some(after.clone()),
        Operation::RenameNode { after, .. } => {
            let old = std::mem::replace(&mut o.name, after.clone());
            rename_uses(s, &old, after);
        }
        Operation::DeleteNode { .. } => {
            let old = s.objects.remove(i).name;
            for w in s.objects.iter_mut().flat_map(|x| &mut x.inputs).filter(|w| w["src"] == old.as_str()) {
                *w = Value::Null;
            }
        }
    }
    Ok(())
}

/// Where the operator of an operation stands, once it is what the plan expects with the value that the plan replaces.
fn locate(s: &Snapshot, op: &Operation, t: &Target) -> Res<usize> {
    let (id, ids) = (op.id(), s.ids());
    let i =
        s.objects.iter().position(|o| ids[&o.name] == id).ok_or_else(|| Diagnostic::error("E712", format!("{id} is not on the host")))?;
    let o = &s.objects[i];
    if o.class != op.class() {
        return Err(Diagnostic::error("E712", format!("{id} is a {}", o.class)));
    }
    if let Some((key, before, _)) = op.change() {
        // A rename earlier in the batch may already have changed how references print.
        let have = observed(o, &s.fields(o, &ids, t), &key);
        if have.as_ref().map(canonical) != Some(canonical(&before)) {
            return Err(Diagnostic::error("E710", format!("{id}.{key} no longer holds the planned previous value")));
        }
    }
    Ok(i)
}

/// Wires follow objects. Operator-valued constants keep pointing at the object as well in this model.
fn rename_uses(s: &mut Snapshot, old: &str, new: &str) {
    for x in &mut s.objects {
        for w in x.inputs.iter_mut().filter(|w| w["src"] == old) {
            w["src"] = json!(new);
        }
        let call = |to: &str| format!("op('{}')", relative(&x.name, to));
        for v in x.params.values_mut() {
            for k in ["value", "source"] {
                if let Some(renamed) = v[k].as_str().and_then(|s| rename_word(s, old, new)) {
                    v[k] = json!(renamed);
                }
            }
            if let Some(e) = v["expr"].as_str() {
                v["expr"] = json!(e.replace(&call(old), &call(new)));
            }
        }
    }
}

/// A list of names with another name for `old`, or `None` if that is not in it.
fn rename_word(list: &str, old: &str, new: &str) -> Option<String> {
    let words = || list.split(' ');
    words().any(|w| w == old).then(|| words().map(|w| if w == old { new } else { w }).collect::<Vec<_>>().join(" "))
}

/// Applies a whole plan in the model. `next` supplies fresh object handles.
pub fn apply_model(s: &Snapshot, p: &Plan, t: &Target, next: &mut u64) -> Res<Snapshot> {
    if s.revision() != p.base_revision {
        return Err(Diagnostic::error("E710", "the snapshot changed after planning"));
    }
    p.require_approvals()?;
    let mut out = s.clone();
    let names = names_after(s, &p.operations);
    for op in &p.operations {
        *next += 1;
        apply_one(&mut out, op, &names, &format!("h{next}"), t)?;
    }
    Ok(out)
}
