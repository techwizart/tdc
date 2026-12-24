//! Exact change plans, their approval requirements, modeled application and read-back checks.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot, owner_tag, physical_at};
use tdc_ir::graph::{Fields, Graph, border, folder_of, relative};
use tdc_ir::kernel::edits::{Entry, diff_checked};
use tdc_schema::canon::{Interner, digest};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

pub const FORMAT: &str = "tdl.plan/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Operation {
    CreateNode {
        id: String,
        name: String,
        expected_type: String,
        position: [i64; 2],
        inputs: Vec<Value>,
        params: BTreeMap<String, Value>,
        content: Option<String>,
    },
    RenameNode {
        id: String,
        expected_type: String,
        before: String,
        after: String,
    },
    SetParam {
        id: String,
        expected_type: String,
        field: String,
        mode: String,
        before: Value,
        after: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_mode: Option<String>,
    },
    SetInput {
        id: String,
        expected_type: String,
        slot: usize,
        before: Value,
        after: Value,
    },
    SetContent {
        id: String,
        expected_type: String,
        before: Option<String>,
        after: String,
    },
    DeleteNode {
        id: String,
        expected_type: String,
        name: String,
    },
}

impl Operation {
    pub fn id(&self) -> &str {
        match self {
            Operation::CreateNode { id, .. }
            | Operation::RenameNode { id, .. }
            | Operation::SetParam { id, .. }
            | Operation::SetInput { id, .. }
            | Operation::SetContent { id, .. }
            | Operation::DeleteNode { id, .. } => id,
        }
    }

    pub fn class(&self) -> &str {
        match self {
            Operation::CreateNode { expected_type, .. }
            | Operation::RenameNode { expected_type, .. }
            | Operation::SetParam { expected_type, .. }
            | Operation::SetInput { expected_type, .. }
            | Operation::SetContent { expected_type, .. }
            | Operation::DeleteNode { expected_type, .. } => expected_type,
        }
    }

    /// Field key, previous value and desired value, in the form used by `Graph::fields`.
    pub fn change(&self) -> Option<(String, Value, Value)> {
        Some(match self {
            Operation::RenameNode { before, after, .. } => ("name".into(), json!(before), json!(after)),
            Operation::SetParam { field, mode, before, after, before_mode, .. } => {
                (format!("par.{field}"), join(before_mode.as_ref().unwrap_or(mode), before), join(mode, after))
            }
            Operation::SetInput { slot, before, after, .. } => (format!("in.{slot}"), before.clone(), after.clone()),
            Operation::SetContent { before, after, .. } => ("content".into(), json!(before), json!(after)),
            _ => return None,
        })
    }
}

/// Splits a driver value into its mode and payload.
fn split(v: Option<&Value>) -> (String, Value) {
    let Some(v) = v else { return ("unknown".into(), Value::Null) };
    let mode = v["mode"].as_str().unwrap_or("unknown").to_string();
    let payload = match mode.as_str() {
        "constant" => v["value"].clone(),
        "reference" => v["target"].clone(),
        "expression" => v["expr"].clone(),
        "bind" => json!({"target": v["target"], "param": v["param"]}),
        "export" => json!({"source": v["source"], "channel": v["channel"]}),
        "opaque" => v["raw"].clone(),
        _ => Value::Null,
    };
    (mode, payload)
}

fn join(mode: &str, p: &Value) -> Value {
    match mode {
        "constant" => json!({"mode": mode, "value": p}),
        "reference" => json!({"mode": mode, "target": p}),
        "expression" => json!({"mode": mode, "expr": p}),
        "bind" => json!({"mode": mode, "target": p["target"], "param": p["param"]}),
        "export" => json!({"mode": mode, "source": p["source"], "channel": p["channel"]}),
        "opaque" => json!({"mode": mode, "raw": p}),
        _ => json!({"mode": mode}),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Precondition {
    pub name: String,
    pub class: String,
    pub handle: Option<String>,
    pub owner: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub format: String,
    pub root: String,
    pub project: String,
    pub session: String,
    pub build: String,
    /// Fingerprint of the catalog and adapters that produced the target graph.
    pub target: String,
    pub policy: String,
    pub base_revision: String,
    pub synthetic_identity: bool,
    #[serde(default)]
    pub root_object: Option<tdc_backend::snapshot::RootObject>,
    /// Digest of the author graph and the overrides that become the base after confirmation.
    #[serde(default)]
    pub intent: String,
    pub operations: Vec<Operation>,
    pub preconditions: BTreeMap<String, Precondition>,
    /// keep, reset or unknown for every stateful operator that the plan touches.
    pub state: BTreeMap<String, String>,
    pub approvals_required: BTreeSet<String>,
    pub approvals: BTreeSet<String>,
    /// Pulses are listed and never executed here.
    pub pulses: Vec<(String, String)>,
    pub notes: Vec<String>,
    /// Controlled fields after a successful application.
    pub result: BTreeMap<String, Fields>,
    pub removed: Vec<String>,
}

pub struct Request<'a> {
    pub graph: &'a Graph,
    pub live: &'a Snapshot,
    pub target: &'a Target,
    pub deletes: &'a BTreeSet<String>,
    pub approvals: &'a BTreeSet<String>,
}

pub fn default_value() -> Value {
    json!({"mode": "default"})
}

/// Observed value of a field: a listed value, a known default, or unknown.
pub fn observed(o: &Object, f: &Fields, key: &str) -> Option<Value> {
    f.get(key)
        .cloned()
        .or_else(|| (key.starts_with("par.") && o.defaults_observed).then(default_value))
        .or_else(|| key.starts_with("in.").then_some(Value::Null))
}

/// The catalog must describe the host. An empty build or a missing platform means that the host does not report it.
pub fn compatible_host(build: &str, platform: Option<&str>, t: &Target) -> Res<()> {
    if let Some(p) = platform.filter(|p| *p != t.catalog.platform) {
        return Err(Diagnostic::error("E401", format!("the host runs on {p}, the catalog describes {}", t.catalog.target()))
            .types(&t.catalog.platform, p));
    }
    if !build.is_empty() && build != t.catalog.build {
        return Err(Diagnostic::error("E401", format!("the host runs build {build}, the catalog describes {}", t.catalog.target()))
            .types(&t.catalog.build, build));
    }
    Ok(())
}

pub fn build(r: &Request) -> Res<Plan> {
    let (g, live, t) = (r.graph, r.live, r.target);
    g.require_applicable()?;
    g.check(t)?;
    g.check_components()?;
    live.validate()?;
    if live.root != g.root {
        return Err(Diagnostic::error("E712", format!("the snapshot shows {}, the program targets {}", live.root, g.root)));
    }
    if g.target != t.fingerprint() {
        return Err(Diagnostic::error(
            "E401",
            format!("the graph was built for another catalog or adapter file than {}", t.catalog.target()),
        )
        .types(t.fingerprint(), &g.target));
    }
    compatible_host(&live.build, live.platform.as_deref(), t)?;
    let ids = live.ids();
    let mut p = Plan {
        format: FORMAT.into(),
        root: g.root.clone(),
        project: live.project.clone(),
        session: live.session.clone(),
        build: live.build.clone(),
        target: g.target.clone(),
        policy: g.policy.clone(),
        base_revision: live.revision(),
        synthetic_identity: live.synthetic_identity,
        root_object: live.root_object.clone(),
        intent: String::new(),
        operations: vec![],
        preconditions: BTreeMap::new(),
        state: BTreeMap::new(),
        approvals_required: BTreeSet::new(),
        approvals: r.approvals.clone(),
        pulses: g.pulses.clone(),
        notes: vec![],
        result: BTreeMap::new(),
        removed: vec![],
    };
    if live.synthetic_identity {
        p.notes.push("identities were derived from names in a document; this plan is a preview and cannot be applied".into());
    }
    if !live.complete {
        p.notes.push("the snapshot is partial; absent operators were not treated as deleted".into());
    }
    let (mut creates, mut renames, mut params, mut contents, mut inputs, mut deletes) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    let along: BTreeSet<String> = r.deletes.iter().filter_map(|id| live.by_id(id)).flat_map(|o| companions(live, o)).collect();
    for id in r.deletes {
        let Some(o) = live.by_id(id) else { continue };
        authorize_removal(live, o, id, g, t, &along)?;
        let inside = format!("{}/", o.name);
        let stays = |x: &&Object| x.name.starts_with(&inside) && !r.deletes.contains(&ids[&x.name]) && !along.contains(&x.name);
        if let Some(x) = live.objects.iter().find(stays) {
            return Err(Diagnostic::error("E731", format!("{} still contains {}", o.name, x.name)).path(id));
        }
        p.preconditions.insert(id.clone(), precondition(o));
        p.approvals_required.insert(format!("delete:{id}"));
        p.removed.push(id.clone());
        deletes.push(Operation::DeleteNode { id: id.clone(), expected_type: o.class.clone(), name: o.name.clone() });
    }
    for n in &g.nodes {
        let want = g.fields(n);
        let Some(o) = live.by_id(&n.id) else {
            if let Some(o) = live.object(&n.name)
                && !r.deletes.contains(&ids[&o.name])
            {
                return Err(Diagnostic::error(
                    "E731",
                    format!("name {} is taken by an operator that this project does not manage", n.name),
                )
                .path(&n.id));
            }
            if !live.complete {
                return Err(Diagnostic::error(
                    "E702",
                    format!("{} is not visible in a partial snapshot, so it cannot be created safely", n.id),
                )
                .path(&n.id));
            }
            creates.push(Operation::CreateNode {
                id: n.id.clone(),
                name: n.name.clone(),
                expected_type: n.class.clone(),
                position: n.position,
                inputs: n.inputs.iter().map(|w| serde_json::to_value(w).expect("serializable")).collect(),
                params: want.iter().filter_map(|(k, v)| Some((k.strip_prefix("par.")?.to_string(), v.clone()))).collect(),
                content: n.content.as_ref().map(|c| c.text.clone()),
            });
            p.result.insert(n.id.clone(), want);
            continue;
        };
        if o.class != n.class {
            return Err(Diagnostic::error(
                "E731",
                format!(
                    "{} is a {} on the host and a {} in the program; replacing it needs an explicit delete first",
                    n.id, o.class, n.class
                ),
            )
            .path(&n.id));
        }
        let have = live.fields(o, &ids, t);
        let mut desired: BTreeMap<String, Option<Value>> = want.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
        for (k, d) in &n.params {
            if matches!(d, tdc_ir::graph::Driver::ResetToDefault) {
                desired.insert(format!("par.{k}"), Some(default_value()));
            }
        }
        for slot in n.inputs.len()..o.inputs.len() {
            desired.insert(format!("in.{slot}"), Some(Value::Null));
        }
        // Recorded for every retained operator: an untouched one can be replaced just as well.
        p.preconditions.insert(n.id.clone(), precondition(o));
        let mut touched: Vec<String> = vec![];
        for (key, before, after) in field_diff(|k| observed(o, &have, k), &desired) {
            touched.push(key.clone());
            let (id, class) = (n.id.clone(), n.class.clone());
            if let Some(f) = key.strip_prefix("par.") {
                let (mode, after) = split(Some(&after));
                let (bm, before) = split(before.as_ref());
                params.push(Operation::SetParam {
                    id,
                    expected_type: class,
                    field: f.into(),
                    before,
                    after,
                    before_mode: (bm != mode).then_some(bm),
                    mode,
                });
            } else if let Some(s) = key.strip_prefix("in.") {
                inputs.push(Operation::SetInput {
                    id,
                    expected_type: class,
                    slot: s.parse().expect("slot"),
                    before: before.unwrap_or(Value::Null),
                    after,
                });
            } else if key == "content" {
                match &o.consumers {
                    None => {
                        return Err(Diagnostic::error("E610", format!("consumers of {} are unknown; its text cannot be replaced", n.id))
                            .path(&n.id));
                    }
                    Some(c) if !c.is_empty() => {
                        return Err(
                            Diagnostic::error("E731", format!("{} is used outside the project by {}", n.id, c.join(", "))).path(&n.id)
                        );
                    }
                    _ => {}
                }
                contents.push(Operation::SetContent {
                    id,
                    expected_type: class,
                    before: o.content.clone(),
                    after: after.as_str().unwrap_or_default().into(),
                });
            } else {
                let inside = format!("{}/", o.name);
                if folder_of(&o.name) != folder_of(&n.name) || live.objects.iter().any(|x| x.name.starts_with(&inside)) {
                    let m = format!("{} should be {}; rename the component back in the network editor", o.name, n.name);
                    return Err(Diagnostic::error("E731", m).path(&n.id));
                }
                renames.push(Operation::RenameNode { id, expected_type: class, before: o.name.clone(), after: n.name.clone() });
            }
        }
        if !touched.is_empty() {
            let contract = t.adapters.classes.get(&n.class);
            let edge = n.id.ends_with("/@") || border(&n.id).is_some() && g.generated.contains(&n.id);
            let impact = match contract {
                _ if edge => None,
                Some(c) if !c.stateful && n.state_id.is_none() => None,
                Some(c) => {
                    let safe = touched
                        .iter()
                        .all(|k| k == "name" || k.strip_prefix("par.").is_some_and(|f| c.state_safe_params.iter().any(|s| s == f)));
                    Some(if safe { "keep" } else { "unknown" })
                }
                None => Some("unknown"),
            };
            if let Some(i) = impact {
                p.state.insert(n.id.clone(), i.into());
                if i != "keep" {
                    p.approvals_required.insert(format!("state:{}", n.id));
                }
            }
        }
        p.result.insert(n.id.clone(), desired.into_iter().filter_map(|(k, v)| Some((k, v?))).collect());
    }
    // A component is made before its contents and removed after them.
    let depth = |o: &Operation| match o {
        Operation::CreateNode { name, .. } | Operation::DeleteNode { name, .. } => name.matches('/').count(),
        _ => 0,
    };
    creates.sort_by_key(depth);
    deletes.sort_by_key(|o| std::cmp::Reverse(depth(o)));
    // Structure first, then drivers and wires. Renames come late so that previous values still print old names.
    p.operations = [creates, params, contents, inputs, renames, deletes].concat();
    check_policy(&p)?;
    Ok(p)
}

/// Compares fields through the verified kernel: interned values under a common sorted key set.
fn field_diff(have: impl Fn(&str) -> Option<Value>, want: &BTreeMap<String, Option<Value>>) -> Vec<(String, Option<Value>, Value)> {
    let mut pool = Interner::default();
    let keys: Vec<&String> = want.keys().collect();
    let row = |i: usize, value: u64| Entry { key: i as u64, value };
    let before: Vec<Option<Value>> = keys.iter().map(|k| have(k)).collect();
    let s: Vec<Entry> = before.iter().enumerate().map(|(i, v)| row(i, pool.optional(v.as_ref()))).collect();
    let d: Vec<Entry> = keys.iter().enumerate().map(|(i, k)| row(i, pool.optional(want[*k].as_ref()))).collect();
    let (edits, _) = diff_checked(&s, &d);
    edits
        .iter()
        .filter_map(|e| {
            let i = e.key as usize;
            Some((keys[i].clone(), before[i].clone(), want[keys[i]].clone()?))
        })
        .collect()
}

fn precondition(o: &Object) -> Precondition {
    Precondition { name: o.name.clone(), class: o.class.clone(), handle: o.handle.clone(), owner: o.owner.clone() }
}

/// Operators that the host docked at `o` on its own and that disappear together with it, such as the help texts of a shader.
fn companions(live: &Snapshot, o: &Object) -> Vec<String> {
    let home = o.name.rsplit_once('/').map_or(String::new(), |(h, _)| format!("{h}/"));
    let docked = o.opaque["docked"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|d| format!("{home}{d}"));
    docked.filter(|n| live.object(n).is_some_and(|x| x.logical_id.is_none())).collect()
}

fn authorize_removal(live: &Snapshot, o: &Object, id: &str, g: &Graph, t: &Target, along: &BTreeSet<String>) -> Res<()> {
    let deny = |m: String| Err(Diagnostic::error("E731", m).path(id));
    if o.owner.as_deref() != Some(owner_tag(&live.project).as_str()) {
        return deny(format!("ownership of {} is not confirmed", o.name));
    }
    match &o.consumers {
        None => return deny(format!("consumers of {} are unknown", o.name)),
        Some(c) if !c.is_empty() => return deny(format!("{} is still used by {}", o.name, c.join(", "))),
        _ => {}
    }
    let known = o.opaque.is_null()
        || o.opaque.as_object().is_some_and(|m| m.len() == 1)
            && o.opaque["docked"].as_array().is_some_and(|d| d.len() == companions(live, o).len());
    if !known || !t.catalog.classes.contains_key(&o.class) {
        return deny(format!("{} holds data that this version cannot interpret", o.name));
    }
    let user = live.objects.iter().find(|x| {
        let managed =
            x.logical_id.as_ref().is_some_and(|i| g.node(i).is_some()) && live.by_id(x.logical_id.as_deref().unwrap_or_default()).is_some();
        !managed
            && !along.contains(&x.name)
            && x.name != o.name
            && live.by_id(x.logical_id.as_deref().unwrap_or_default()).is_none()
            && mentions(x, &o.name, &live.root)
    });
    match user {
        Some(u) => deny(format!("{} is still used by the user operator {}", o.name, u.name)),
        None => Ok(()),
    }
}

/// Conservative: any text that contains the name counts as a use.
fn mentions(x: &Object, name: &str, root: &str) -> bool {
    let full = format!("{root}/{name}");
    let word = |s: &str| s == name || s == full || s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == name);
    let mut hit = x.inputs.iter().any(|w| w["src"].as_str().is_some_and(word));
    hit |= x.params.values().any(|v| ["value", "expr", "source"].iter().any(|k| v[*k].as_str().is_some_and(word)));
    hit | x.content.as_deref().is_some_and(word)
}

/// The policy is enforced on final actions, whatever produced them.
pub fn check_policy(p: &Plan) -> Res<()> {
    for op in &p.operations {
        let mut modes: Vec<&str> = vec![];
        let mut text = false;
        match op {
            Operation::CreateNode { params, content, .. } => {
                modes.extend(params.values().filter_map(|v| v["mode"].as_str()));
                text = content.is_some();
            }
            Operation::SetParam { mode, .. } => modes.push(mode),
            Operation::SetContent { .. } => text = true,
            _ => {}
        }
        let code = modes.iter().any(|m| ["expression", "bind", "opaque"].contains(m));
        if (code && p.policy == "native") || (text && !["declared", "open"].contains(&p.policy.as_str())) {
            return Err(Diagnostic::error("E610", format!("policy `{}` does not allow new code in {}", p.policy, op.id())).path(op.id()));
        }
    }
    Ok(())
}

impl Plan {
    pub fn hash(&self) -> String {
        digest(&serde_json::to_value(self).expect("serializable"))
    }

    /// Operators that this plan creates.
    pub fn created(&self) -> BTreeSet<String> {
        self.operations.iter().filter(|o| matches!(o, Operation::CreateNode { .. })).map(|o| o.id().to_string()).collect()
    }

    /// Size of the change: operators and fields by kind of operation. `kept` operators are not touched.
    pub fn changes(&self) -> BTreeMap<&'static str, usize> {
        let mut m = BTreeMap::from([("create", 0), ("delete", 0), ("rename", 0), ("set", 0), ("wire", 0), ("text", 0), ("kept", 0)]);
        let mut touched = BTreeSet::new();
        for o in &self.operations {
            let k = match o {
                Operation::CreateNode { .. } => "create",
                Operation::DeleteNode { .. } => "delete",
                Operation::RenameNode { .. } => "rename",
                Operation::SetParam { .. } => "set",
                Operation::SetInput { .. } => "wire",
                Operation::SetContent { .. } => "text",
            };
            *m.get_mut(k).expect("listed") += 1;
            touched.insert(o.id());
        }
        m.insert("kept", self.preconditions.keys().filter(|k| !touched.contains(k.as_str())).count());
        m
    }

    pub fn missing_approvals(&self) -> Vec<&String> {
        self.approvals_required.difference(&self.approvals).collect()
    }

    pub fn require_approvals(&self) -> Res<()> {
        match self.missing_approvals().first() {
            None => Ok(()),
            Some(a) => {
                Err(Diagnostic::error(if a.starts_with("state:") { "E730" } else { "E731" }, format!("plan needs the approval `{a}`")))
            }
        }
    }

    /// The plan must have been made with the active catalog and adapters. The fingerprint covers build and platform.
    pub fn compatible(&self, t: &Target) -> Res<()> {
        if self.target == t.fingerprint() && self.build == t.catalog.build {
            return Ok(());
        }
        Err(Diagnostic::error("E401", format!("the plan was made with another catalog or adapter file than {}", t.catalog.key()))
            .types(t.fingerprint(), &self.target)
            .fix("select the catalog that the plan was made with", None))
    }

    /// Differences between the promised result and a later observation.
    pub fn verify(&self, live: &Snapshot, t: &Target) -> Vec<String> {
        let ids = live.ids();
        let mut out = vec![];
        // A component that the plan had to create first gets its handle only now.
        let created = match (&self.root_object, &live.root_object) {
            (Some(p), Some(l)) => p.handle == tdc_backend::snapshot::ROOT_NEW && p.owner == l.owner,
            _ => false,
        };
        if self.root_object != live.root_object && !created {
            out.push("the managed component is a different object".into());
        }
        for (id, want) in &self.result {
            let Some(o) = live.by_id(id) else {
                out.push(format!("{id} is missing"));
                continue;
            };
            match self.preconditions.get(id) {
                Some(p) if p.handle != o.handle || p.class != o.class || p.owner != o.owner => {
                    out.push(format!("{id} is a different object"));
                }
                None if !self.operations.iter().any(|x| matches!(x, Operation::CreateNode { id: new, .. } if new == id)) => {
                    out.push(format!("the plan does not record which object {id} was"));
                }
                _ => {}
            }
            let have = live.fields(o, &ids, t);
            for (k, v) in want {
                let x = observed(o, &have, k);
                if x.as_ref().map(tdc_schema::canon::canonical) != Some(tdc_schema::canon::canonical(v)) {
                    out.push(format!("{id}.{k}: expected {v}, observed {}", x.unwrap_or(Value::Null)));
                }
            }
        }
        out.extend(self.removed.iter().filter(|id| live.by_id(id).is_some()).map(|id| format!("{id} still exists")));
        out
    }
}

/// Operator names after the whole batch, so that references may point forward.
pub fn names_after(s: &Snapshot, ops: &[Operation]) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, String> = s.objects.iter().filter_map(|o| Some((o.logical_id.clone()?, o.name.clone()))).collect();
    for op in ops {
        match op {
            Operation::CreateNode { id, name, .. } | Operation::RenameNode { id, after: name, .. } => {
                m.insert(id.clone(), name.clone());
            }
            _ => {}
        }
    }
    m
}

/// Modeled effect of one operation. This is a model of a host, not evidence about TouchDesigner.
pub fn apply_one(s: &mut Snapshot, op: &Operation, names: &BTreeMap<String, String>, handle: &str, t: &Target) -> Res<()> {
    let name = |id: &str| {
        id.strip_prefix(tdc_ir::graph::EXTERNAL).map_or_else(|| names.get(id).cloned().unwrap_or_else(|| id.into()), str::to_string)
    };
    let wire = |v: &Value| v["src"].as_str().map_or(Value::Null, |x| json!({"src": name(x), "out": v["out"].as_u64().unwrap_or(0)}));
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
    let id = op.id();
    let ids = s.ids();
    let i =
        s.objects.iter().position(|o| ids[&o.name] == id).ok_or_else(|| Diagnostic::error("E712", format!("{id} is not on the host")))?;
    let o = &s.objects[i];
    if o.class != op.class() {
        return Err(Diagnostic::error("E712", format!("{id} is a {}", o.class)));
    }
    if let Some((key, before, _)) = op.change() {
        // A rename earlier in the batch may already have changed how references print.
        let have = observed(o, &s.fields(o, &ids, t), &key);
        let known = have.as_ref().map(tdc_schema::canon::canonical);
        if known != Some(tdc_schema::canon::canonical(&before)) {
            return Err(Diagnostic::error("E710", format!("{id}.{key} no longer holds the planned previous value")));
        }
    }
    let old = o.name.clone();
    let o = &mut s.objects[i];
    match op {
        Operation::SetParam { field, mode, after, .. } if mode == "default" => {
            let _ = after;
            o.params.remove(field);
        }
        Operation::SetParam { field, mode, after, .. } => {
            let v = physical_at(&o.name, &join(mode, after), &name);
            o.params.insert(field.clone(), v);
            o.evaluated.remove(field);
        }
        Operation::SetInput { slot, after, .. } => {
            while o.inputs.len() <= *slot {
                o.inputs.push(Value::Null);
            }
            o.inputs[*slot] = wire(after);
            while o.inputs.last().is_some_and(Value::is_null) {
                o.inputs.pop();
            }
        }
        Operation::SetContent { after, .. } => o.content = Some(after.clone()),
        Operation::RenameNode { after, .. } => {
            o.name = after.clone();
            rename_uses(s, &old, after);
        }
        Operation::DeleteNode { .. } => {
            s.objects.remove(i);
            for x in &mut s.objects {
                for w in &mut x.inputs {
                    if w["src"].as_str() == Some(old.as_str()) {
                        *w = Value::Null;
                    }
                }
            }
        }
        Operation::CreateNode { .. } => {}
    }
    Ok(())
}

/// Wires follow objects. Operator-valued constants keep pointing at the object as well in this model.
fn rename_uses(s: &mut Snapshot, old: &str, new: &str) {
    for x in &mut s.objects {
        for w in &mut x.inputs {
            if w["src"].as_str() == Some(old) {
                w["src"] = json!(new);
            }
        }
        for v in x.params.values_mut() {
            for k in ["value", "source"] {
                if v[k].as_str() == Some(old) {
                    v[k] = json!(new);
                }
            }
            if let Some(e) = v["expr"].as_str() {
                let call = |to: &str| format!("op('{}')", relative(&x.name, to));
                v["expr"] = json!(e.replace(&call(old), &call(new)));
            }
        }
    }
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
