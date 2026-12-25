//! Exact change plans, their approval requirements, modeled application and read-back checks.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot, owner_tag, physical_at};
use tdc_ir::graph::{Fields, Graph, border, folder_of, relative};
use tdc_ir::kernel::edits::{Entry, diff_checked};
use tdc_ir::kernel::own::{Gift, Given, gift};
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
        "references" => v["targets"].clone(),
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
        "references" => json!({"mode": mode, "targets": p}),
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
    /// What was inside a component from a file that this plan removes or replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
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

/// Present value of a switch that the program did not manage so far.
pub fn switch(flags: &BTreeMap<String, bool>, key: &str) -> Option<Value> {
    let v = flags.get(key.strip_prefix("par.")?.strip_prefix(tdc_ir::graph::FLAG)?)?;
    Some(json!({"mode": "constant", "value": v}))
}

/// Observed value of a field: a listed value, a known default, or unknown.
pub fn observed(o: &Object, f: &Fields, key: &str) -> Option<Value> {
    f.get(key)
        .cloned()
        .or_else(|| switch(&o.flags, key))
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
    let along: BTreeSet<String> =
        r.deletes.iter().filter_map(|id| live.by_id(id)).flat_map(|o| [companions(live, o), factory(live, r, o)].concat()).collect();
    for id in r.deletes {
        let Some(o) = live.by_id(id) else { continue };
        authorize_removal(live, o, id, g, t, &along)?;
        let inside = format!("{}/", o.name);
        let stays = |x: &&Object| x.name.starts_with(&inside) && !r.deletes.contains(&ids[&x.name]) && !along.contains(&x.name);
        if let Some(x) = live.objects.iter().find(stays) {
            let why = match (x.opaque["factory"].as_str(), &x.consumers) {
                (Some("changed"), _) => ", which TouchDesigner made and somebody changed".into(),
                (Some("unknown"), _) => format!(", and {UNKNOWN}; delete it by hand if it may go"),
                (Some(_), Some(c)) => format!(", which is used by {}", c.join(", ")),
                (Some(_), None) => ", whose users are unknown".into(),
                (None, _) => String::new(),
            };
            return Err(Diagnostic::error("E731", format!("{} still contains {}{why}", o.name, x.name)).path(id));
        }
        p.preconditions.insert(id.clone(), precondition(o));
        if o.params.contains_key(tdc_ir::graph::TOX) {
            p.preconditions.get_mut(id).expect("just added").inside = o.inside.clone();
            p.notes.push(format!("everything that somebody changed inside {} goes with it", o.name));
        }
        if o.inside_changed {
            p.notes.push(format!("somebody added or removed operators inside {}; they go with it", o.name));
        }
        p.approvals_required.insert(format!("delete:{id}"));
        p.removed.push(id.clone());
        deletes.push(Operation::DeleteNode { id: id.clone(), expected_type: o.class.clone(), name: o.name.clone() });
    }
    let mut emptied: BTreeSet<String> = BTreeSet::new();
    let mut resized: BTreeMap<&str, Vec<String>> = BTreeMap::new();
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
        let initial = format!("par.{}", tdc_ir::graph::INITIAL);
        if let Some(v) = want.get(&initial) {
            let new = observed(o, &have, &initial).as_ref() != Some(v);
            let docked = companions_of_all(live);
            for x in live.objects.iter().filter(|x| x.logical_id.is_none() && folder_of(&x.name) == o.name) {
                let own = x.name.rsplit('/').next().unwrap_or(&x.name);
                if !new || !x.opaque["factory"].is_string() {
                    // Said in every plan, because the program asks for a component without such things.
                    if !docked.contains(&x.name) {
                        p.notes.push(format!(
                            "{} is not known to come from TouchDesigner itself, so `:initial :empty` leaves it there",
                            x.name
                        ));
                    }
                    continue;
                }
                match gift(given(live, r, x, true, false)) {
                    (Gift::Goes, _) => {
                        p.approvals_required.insert(format!("delete:{}/{own}", n.id));
                        p.notes.push(format!("{} is removed; TouchDesigner put it there and nobody changed it", x.name));
                        emptied.insert(x.name.clone());
                    }
                    _ => {
                        let m = match x.opaque["factory"].as_str() {
                            Some("unknown") => format!("{} cannot start empty: it holds {}, and {UNKNOWN}", o.name, x.name),
                            Some("changed") => {
                                format!("{} cannot start empty: TouchDesigner made {}, but somebody changed it", o.name, x.name)
                            }
                            _ => format!("{} cannot start empty: TouchDesigner made {}, but something uses it", o.name, x.name),
                        };
                        return Err(Diagnostic::error("E731", m)
                            .path(&n.id)
                            .fix("remove it by hand, or leave `:initial :empty` out of the program", None));
                    }
                }
            }
        }
        if let Some(x) = upgrade(o, want.get(&format!("par.{}", tdc_ir::graph::TOX))) {
            replace(&mut p, o, n, t, &x, &desired)?;
        }
        for (key, before, after) in field_diff(|k| observed(o, &have, k), &desired) {
            // Switches do not touch what an operator remembers.
            if !key.strip_prefix("par.").is_some_and(tdc_ir::graph::is_state) {
                touched.push(key.clone());
            }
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
        if touched
            .iter()
            .any(|k| k == "in.0" || t.catalog.classes.get(&n.class).is_some_and(|c| c.family == "TOP") && k.starts_with("par."))
        {
            resized.insert(n.id.as_str(), touched.clone());
        }
        if !touched.is_empty() {
            let contract = t.adapters.classes.get(&n.class);
            let edge = n.id.ends_with("/@") || g.edges.contains(&n.id);
            let impact = match contract {
                _ if edge => None,
                Some(c) if !c.stateful && n.state_id.is_none() => None,
                Some(c) => {
                    let safe = touched
                        .iter()
                        .all(|k| k == "name" || k.strip_prefix("par.").is_some_and(|f| c.state_safe_params.iter().any(|s| s == f)));
                    Some(if safe { "keep" } else { "unknown" })
                }
                None if n.state_id.is_none() && t.stateless(&n.class) => None,
                None => Some("unknown"),
            };
            if let Some(i) = impact
                && p.state.get(&n.id).is_none_or(|s| s != "reset")
            {
                p.state.insert(n.id.clone(), i.into());
                if i != "keep" {
                    p.approvals_required.insert(format!("state:{}", n.id));
                }
            }
        }
        p.result.insert(n.id.clone(), desired.into_iter().filter_map(|(k, v)| Some((k, v?))).collect());
    }
    for x in live
        .objects
        .iter()
        .filter(|x| x.logical_id.is_none() && x.opaque["factory"].is_string() && !along.contains(&x.name) && !emptied.contains(&x.name))
    {
        let m = format!("{} was put there by TouchDesigner; the program does not manage it, and it stays", x.name);
        let shown = x.flags.iter().any(|f| *f.1 && t.flags().iter().any(|k| k.attribute == *f.0 && k.name == "render"));
        p.notes.push(if shown { m + "; it is drawn too, `:initial :empty` on the component removes it" } else { m });
    }
    // An operator that keeps an image loses it when what comes in gets another size, although nothing of itself changes. Borders of components
    // are left out, so that the real source counts.
    if g.nodes.iter().any(|n| t.memory(&n.class).is_some()) {
        let real = g.direct();
        for n in real.nodes.iter().filter(|n| live.by_id(&n.id).is_some()) {
            let Some(m) = t.memory(&n.class) else { continue };
            let mut at = n.inputs.get(m.input).and_then(Option::as_ref);
            for _ in 0..64 {
                let Some(from) = at.and_then(|w| real.node(&w.src)) else { break };
                let changed = |k: &str| resized.get(from.id.as_str()).is_some_and(|v| v.iter().any(|x| x == k));
                let set = |k: &String| match from.params.get(k) {
                    Some(tdc_ir::graph::Driver::Constant { value }) => value.as_str().map(String::from),
                    _ => None,
                };
                let alone = m.own.iter().all(|(k, v)| set(k).is_some_and(|x| v.contains(&x)))
                    && m.follows.iter().all(|(k, v)| set(k).is_some_and(|x| !v.contains(&x)));
                if m.params.iter().any(|p| changed(&format!("par.{p}"))) || !alone && changed("in.0") {
                    p.state.insert(n.id.clone(), "unknown".into());
                    p.approvals_required.insert(format!("state:{}", n.id));
                    p.notes.push(format!(
                        "{} gets another source, size or format, so {} may lose the image that it keeps, or keep the old size until it is reset",
                        from.name, n.name
                    ));
                    break;
                }
                if alone {
                    break;
                }
                at = from.inputs.first().and_then(Option::as_ref);
            }
        }
    }
    // TouchDesigner cannot carry an operator into another network, so a new place in the program means a new operator.
    let last = |id: &str| id.trim_end_matches("/@").rsplit('/').next().unwrap_or(id).to_string();
    let made: Vec<(String, String)> = creates.iter().map(|o: &Operation| (o.id().to_string(), o.class().to_string())).collect();
    let edge = |o: &Operation| {
        let at = |k: &String| k.starts_with("enter ") || k.starts_with("leave ");
        border(o.id()).is_some() && t.adapters.lowering.iter().any(|(k, r)| at(k) && r.class == o.class())
    };
    for d in deletes.iter().filter(|d| !edge(d)) {
        let same = |c: &&(String, String)| c.1 == d.class() && last(&c.0) == last(d.id());
        if let [one] = made.iter().filter(same).collect::<Vec<_>>()[..] {
            p.notes.push(format!(
                "{} is made again as {}: an operator cannot move to another component, so what it remembers and what was changed in it by hand is lost",
                d.id(),
                one.0
            ));
        }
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
    // A file runs in TouchDesigner only after somebody said yes to exactly this file. What stands there already has run.
    let runs = |x: &Object| tdc_schema::custom::Tox::read(x.params.get(tdc_ir::graph::TOX)?["value"].as_str()?);
    let known: BTreeSet<String> = live.objects.iter().filter(|x| x.logical_id.is_some()).filter_map(runs).map(|f| f.1).collect();
    for (path, sha) in p.loads() {
        if !known.contains(&sha) {
            p.approvals_required.insert(tdc_schema::custom::Tox::approval(&path, &sha));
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

/// End of an approval for a file that TouchDesigner finds on its own computer.
const UNCHECKED: &str = "#unchecked";

/// Files of an operator before and after, if the component is to come from another file now.
fn upgrade(o: &Object, want: Option<&Value>) -> Option<(String, String)> {
    let read = |v: &Value| tdc_schema::custom::Tox::read(v["value"].as_str()?);
    let (old, new) = (read(o.params.get(tdc_ir::graph::TOX)?)?, read(want?)?);
    (old.1 != new.1).then_some((old.0, new.0))
}

/// What another version of a component from a file means: which parameters come, go or change their kind, and what a person would lose.
/// The bridge finds the same again before it replaces anything.
fn replace(
    p: &mut Plan,
    o: &Object,
    n: &tdc_ir::graph::Node,
    t: &Target,
    files: &(String, String),
    want: &BTreeMap<String, Option<Value>>,
) -> Res<()> {
    let deny = |m: String| Err(Diagnostic::error("E731", m).path(&n.id));
    if let Some(k) = o.opaque.as_object().and_then(|m| m.keys().find(|k| *k != "flags")) {
        return deny(format!("{} cannot be replaced by the new {}: it has `{k}`, which a new component would not have", o.name, files.1));
    }
    let new = &t.tox(&n.class).expect("a graph with this field was checked").interface.params;
    let old = &o.interface;
    let text = |v: Vec<&String>| v.into_iter().cloned().collect::<Vec<_>>().join(", ");
    let mut parts = vec![];
    let added = text(new.keys().filter(|k| !old.contains_key(*k)).collect());
    let gone = text(old.keys().filter(|k| !new.contains_key(*k)).collect());
    let plain = |k: &str| {
        let mut x = old[k].clone();
        x["driver"] = Value::Null;
        x
    };
    let kind = |k: &&String| carries(&plain(k), new.get(*k)) == "no";
    let changed = text(old.keys().filter(kind).collect());
    for (what, names) in [("new parameters", added), ("parameters that go", gone), ("parameters of another kind", changed)] {
        if !names.is_empty() {
            parts.push(format!("{what}: {names}"));
        }
    }
    let interface = if parts.is_empty() { "its parameters stay".to_string() } else { parts.join("; ") };
    p.notes.push(format!(
        "{} is replaced by another version of {}. {interface}. Values of its parameters that you set stay. Everything inside is made new: what somebody changed there, \
         what it remembers and what is in its storage is lost{}",
        o.name,
        files.1,
        if o.inside_changed { ", and so are the operators that somebody added inside" } else { "" }
    ));
    p.preconditions.get_mut(&n.id).expect("every operator that stays has one").inside = o.inside.clone();
    for (k, x) in old {
        let used = x["used"].as_array().is_some_and(|u| !u.is_empty());
        let by_hand = x["moved"] == json!(true) && !want.contains_key(&format!("par.{k}"));
        if !used && !by_hand {
            continue;
        }
        let what = match carries(&if by_hand { x.clone() } else { plain(k) }, new.get(k)) {
            "gone" => "delete",
            "no" => "reset",
            _ => {
                let mode = x["driver"]["mode"].as_str().unwrap_or("constant");
                if by_hand && !["constant", "expression", "bind"].contains(&mode) {
                    return deny(format!(
                        "{}.{k} is driven by a channel export, which cannot be carried over; remove the export first",
                        o.name
                    ));
                }
                continue;
            }
        };
        p.approvals_required.insert(format!("{what}:{}#{k}", n.id));
        if used {
            let by: Vec<&str> = x["used"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            p.notes.push(format!("{}.{k} is read by {}", o.name, by.join(", ")));
        }
    }
    p.state.insert(n.id.clone(), "reset".into());
    p.approvals_required.insert(format!("state:{}", n.id));
    Ok(())
}

/// Whether a parameter of a component goes over to another version of its file: `yes`, `no` or `gone`. The same table as `carries` in the bridge.
/// `have` holds type, style and driver; without a driver only the kind counts.
pub fn carries(have: &Value, to: Option<&tdc_schema::custom::Told>) -> &'static str {
    const TEXTS: &[&str] = &["ParStr", "ParFile", "ParFileSave", "ParFolder", "ParStrMenu"];
    let Some(to) = to else { return "gone" };
    let (a, b) = (have["type"].as_str().unwrap_or_default(), to.ty.as_str());
    let style = have["style"].as_str().unwrap_or_default();
    let good = |x: bool| if x { "yes" } else { "no" };
    if a != b && (a, b) != ("ParInt", "ParFloat") && !(TEXTS.contains(&a) && TEXTS.contains(&b)) {
        return "no";
    }
    let family = |s: &str| s.replace("Multi", "");
    if b == "ParOP" && family(&to.style) != "OP" && family(&to.style) != family(style) {
        return "no";
    }
    let d = &have["driver"];
    if d["mode"] != "constant" {
        return "yes";
    }
    let v = &d["value"];
    match b {
        "ParMenu" => good(v.as_str().is_some_and(|v| to.menu.iter().flatten().any(|m| m == v))),
        "ParInt" | "ParFloat" => {
            let edge = |i: usize| to.range.as_ref().and_then(|r| r[i].as_f64());
            let x = v.as_f64().unwrap_or_default();
            good(edge(0).is_none_or(|e| x >= e) && edge(1).is_none_or(|e| x <= e))
        }
        "ParOP" if style.ends_with("Multi") && !to.style.ends_with("Multi") => {
            good(v.as_str().unwrap_or_default().split_whitespace().count() < 2)
        }
        _ => "yes",
    }
}

fn precondition(o: &Object) -> Precondition {
    Precondition { name: o.name.clone(), class: o.class.clone(), handle: o.handle.clone(), owner: o.owner.clone(), inside: None }
}

/// Operators that the host docked at `o` on its own and that disappear together with it, such as the help texts of a shader.
fn companions(live: &Snapshot, o: &Object) -> Vec<String> {
    let home = o.name.rsplit_once('/').map_or(String::new(), |(h, _)| format!("{h}/"));
    let docked = o.opaque["docked"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|d| format!("{home}{d}"));
    docked.filter(|n| live.object(n).is_some_and(|x| x.logical_id.is_none())).collect()
}

/// Said of an operator that looks like one of the host itself, while its identity is not known in this session.
const UNKNOWN: &str = "since the project was opened again nobody can tell whether TouchDesigner or a person made it";

/// Facts about an operator that the host put into a component. Its neighbors of the same origin go together with it, so they are no users.
fn given(live: &Snapshot, r: &Request, x: &Object, asked: bool, leaves: bool) -> Given {
    let same = |y: &Object| folder_of(&y.name) == folder_of(&x.name) && y.logical_id.is_none() && y.opaque["factory"] == "untouched";
    let neighbors: BTreeSet<String> = live.objects.iter().filter(|y| same(y)).map(|y| format!("{}/{}", live.root, y.name)).collect();
    let outside = x.consumers.as_ref().is_none_or(|c| c.iter().any(|c| !neighbors.contains(c)));
    // The host counts only users outside of the program.
    let inside = live.objects.iter().any(|y| {
        let Some(id) = y.logical_id.as_ref().filter(|i| !r.deletes.contains(*i)) else { return false };
        let own = r.graph.node(id);
        let stays = |k: &String| own.is_none_or(|n| !n.params.contains_key(k));
        y.params.iter().filter(|p| stays(p.0)).any(|p| names(p.1, &x.name, &live.root))
    });
    let used = outside || inside || r.graph.externals.contains_key(&x.name);
    Given { fresh: false, untouched: x.opaque["factory"] == "untouched", used, asked, leaves }
}

/// Whether the driver of a parameter refers to this operator. Code may spell the path in many ways, so there its last part is enough.
fn names(v: &Value, name: &str, root: &str) -> bool {
    let own = name.rsplit('/').next().unwrap_or(name);
    let code = |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == own);
    v["value"].as_str().is_some_and(|s| s.split_whitespace().any(|w| w == name || w == format!("{root}/{name}")))
        || v["expr"].as_str().is_some_and(code)
}

fn companions_of_all(live: &Snapshot) -> BTreeSet<String> {
    live.objects.iter().filter(|o| o.logical_id.is_some()).flat_map(|o| companions(live, o)).collect()
}

/// Operators that the host put into this component when it was made, as long as nobody changed or uses them. They disappear together with it.
fn factory(live: &Snapshot, r: &Request, o: &Object) -> Vec<String> {
    let goes = |x: &Object| gift(given(live, r, x, false, true)).0 == Gift::Goes;
    let inside = |x: &&Object| x.logical_id.is_none() && folder_of(&x.name) == o.name && x.opaque["factory"].is_string() && goes(x);
    live.objects.iter().filter(inside).map(|x| x.name.clone()).collect()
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
    let held: Vec<&str> = o.opaque["flags"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !held.is_empty() && o.opaque.as_object().is_some_and(|m| m.keys().all(|k| k == "flags" || k == "docked")) {
        return deny(format!(
            "somebody set the flag {} of {} by hand; take it off first, or remove the operator there",
            held.join(" and "),
            o.name
        ));
    }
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

/// A locked operator would not take what a plan writes. Where the program itself locked it, the plan opens it for the change and locks it again,
/// as a visible step. Data that a person froze is never replaced: the change is written behind the lock, and a note says so.
pub fn reopen(p: &mut Plan, author: &Graph, by_hand: impl Fn(&str, &str) -> bool, live: &Snapshot, t: &Target) {
    let Some(lock) = t.flags().iter().find(|f| f.name == "lock") else { return };
    let field = format!("{}{}", tdc_ir::graph::FLAG, lock.attribute);
    let mut change = BTreeSet::new();
    for o in &p.operations {
        let id = o.id();
        let switch = matches!(o, Operation::SetParam { field, .. } if tdc_ir::graph::is_state(field));
        if !switch && !matches!(o, Operation::CreateNode { .. }) {
            change.insert(id.to_string());
        }
        change.extend(std::iter::successors(tdc_ir::graph::container(id), |c| tdc_ir::graph::container(c)).map(String::from));
    }
    let decided =
        |id: &str| p.operations.iter().any(|o| matches!(o, Operation::SetParam { id: i, field: f, .. } if i == id && *f == field));
    let (mut steps, mut notes) = (vec![], vec![]);
    for id in change.iter().filter(|id| !decided(id)) {
        let Some(o) = live.by_id(id).filter(|o| o.flags.get(&lock.attribute) == Some(&true)) else { continue };
        let ours =
            matches!(author.node(id).and_then(|n| n.params.get(&field)), Some(tdc_ir::graph::Driver::Constant { value }) if *value == true);
        if ours && !by_hand(id, &format!("par.{field}")) {
            steps.push(Operation::SetParam {
                id: id.clone(),
                expected_type: o.class.clone(),
                field: field.clone(),
                mode: "constant".into(),
                before: json!(true),
                after: json!(true),
                before_mode: None,
            });
        } else if !p.removed.contains(id) {
            notes.push(format!(
                "{} is locked by hand and keeps its data; what this plan changes there shows only after it is unlocked",
                o.name
            ));
        }
    }
    let at = p.operations.iter().take_while(|o| matches!(o, Operation::CreateNode { .. })).count();
    p.operations.splice(at..at, steps);
    p.notes.extend(notes);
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
                text = content.is_some() || params.contains_key(tdc_ir::graph::TOX);
            }
            Operation::SetParam { mode, field, .. } => {
                modes.push(mode);
                text = field == tdc_ir::graph::TOX;
            }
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
        let replaced = self.replaced();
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
                Some(p) if p.handle != o.handle && !replaced.contains(id) || p.class != o.class || p.owner != o.owner => {
                    out.push(format!("{id} is a different object"));
                }
                None if !self.operations.iter().any(|x| matches!(x, Operation::CreateNode { id: new, .. } if new == id)) => {
                    out.push(format!("the plan does not record which object {id} was"));
                }
                _ => {}
            }
            let have = live.fields(o, &ids, t);
            for (k, v) in want.iter().filter(|w| !t.is_personal(w.0)) {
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

impl Plan {
    /// Files that this plan loads, as path and hash.
    pub fn loads(&self) -> BTreeSet<(String, String)> {
        let own = tdc_ir::graph::TOX;
        let read = |v: &Value| tdc_schema::custom::Tox::read(v.as_str()?);
        let one = |o: &Operation| match o {
            Operation::CreateNode { params, .. } => read(&params.get(own)?["value"]),
            Operation::SetParam { field, before, after, .. } if field == own => {
                read(after).filter(|a| read(before).is_none_or(|b| b.1 != a.1))
            }
            _ => None,
        };
        self.operations.iter().filter_map(one).collect()
    }

    /// Files that TouchDesigner loads from its own computer because of a parameter that this plan writes: the approval, and which parameter.
    pub fn unchecked(&self, t: &Target) -> Vec<(String, String)> {
        let one = |id: &str, class: &str, field: &str, mode: &str, value: &Value| {
            let what = match (mode, value.as_str()) {
                _ if !t.loads(class, field) => return None,
                ("default", _) => return None,
                ("constant", v) => v.filter(|v| !v.trim().is_empty())?.to_string(),
                _ => format!("{id}.{field}"),
            };
            Some((format!("load:{what}{UNCHECKED}"), format!("{id}.{field}")))
        };
        let row = |o: &Operation| match o {
            Operation::CreateNode { id, expected_type, params, .. } => {
                params.iter().filter_map(|(k, v)| one(id, expected_type, k, v["mode"].as_str().unwrap_or_default(), &v["value"])).collect()
            }
            Operation::SetParam { id, expected_type, field, mode, after, .. } => {
                one(id, expected_type, field, mode, after).into_iter().collect()
            }
            _ => vec![],
        };
        self.operations.iter().flat_map(row).collect()
    }

    /// Components that get another version of their file. TouchDesigner makes a new operator for each.
    pub fn replaced(&self) -> BTreeSet<String> {
        let own = tdc_ir::graph::TOX;
        let read = |v: &Value| tdc_schema::custom::Tox::read(v.as_str()?).map(|x| x.1);
        let one = |o: &Operation| match o {
            Operation::SetParam { id, field, before, after, .. } if field == own && read(before) != read(after) => Some(id.clone()),
            _ => None,
        };
        self.operations.iter().filter_map(one).collect()
    }

    /// A parameter with several operators that this plan writes, replaces or compares.
    pub fn first_list(&self) -> Option<String> {
        let list = |v: &Value| v["mode"] == "references";
        let result = self.result.iter().flat_map(|(id, f)| f.iter().map(move |(k, v)| (id, k, v)));
        let shown = |id: &str, k: &str| format!("{id}.{}", k.trim_start_matches("par."));
        result.into_iter().find(|x| list(x.2)).map(|x| shown(x.0, x.1)).or_else(|| {
            self.operations.iter().find_map(|o| match o {
                Operation::SetParam { id, field, mode, before_mode, .. }
                    if mode == "references" || before_mode.as_deref() == Some("references") =>
                {
                    Some(shown(id, field))
                }
                _ => None,
            })
        })
    }

    /// New list of controls per component, or null where all of them go.
    pub fn control_lists(&self) -> BTreeMap<String, Value> {
        let own = tdc_ir::graph::CONTROLS;
        let one = |o: &Operation| match o {
            Operation::CreateNode { id, params, .. } => params.get(own).map(|v| (id.clone(), v["value"].clone())),
            Operation::SetParam { id, field, mode, after, .. } if field == own => {
                Some((id.clone(), if mode == "constant" { after.clone() } else { Value::Null }))
            }
            _ => None,
        };
        self.operations.iter().filter_map(one).collect()
    }
}

/// What has to be approved about the custom parameters of components, from the facts of the host.
pub fn control_approvals(components: &Value) -> Res<Vec<String>> {
    use tdc_ir::kernel::own::{Facts, Fate, Origin, fate};
    let mut out = vec![];
    for (id, list) in components.as_object().into_iter().flatten() {
        for (name, f) in list.as_object().into_iter().flatten() {
            let yes = |k: &str| f[k] == json!(true);
            let origin = match f["origin"].as_str() {
                Some("program") => Origin::Program,
                Some("adopted") => Origin::Adopted,
                _ => Origin::Person,
            };
            let used = f["used"].as_array().is_some_and(|u| !u.is_empty());
            let facts = Facts {
                exists: yes("exists"),
                origin,
                wanted: yes("wanted"),
                fits: yes("fits"),
                survives: yes("survives"),
                moved: yes("moved"),
                used,
                exported: yes("exported"),
            };
            let what = match fate(facts) {
                (Fate::Refuse, _) if facts.exported && origin == Origin::Program => {
                    let m = format!(
                        "{id}: a channel export drives the parameter {name}, which has to be made again; the export would be lost, so switch it off first"
                    );
                    return Err(Diagnostic::error("E731", m).path(id));
                }
                (Fate::Refuse, _) => {
                    let m =
                        format!("{id} has a parameter {name} already, which was made by hand and has another kind; choose another name");
                    return Err(Diagnostic::error("E731", m).path(id));
                }
                (Fate::Adopt, _) => "adopt",
                (Fate::Remove, true) => "delete",
                (Fate::Reset | Fate::Remake, true) => "reset",
                _ => continue,
            };
            out.push(format!("{what}:{id}#{name}"));
        }
    }
    Ok(out)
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
                let Some(s) = v[k].as_str() else { continue };
                if s.split(' ').any(|w| w == old) {
                    v[k] = json!(s.split(' ').map(|w| if w == old { new } else { w }).collect::<Vec<_>>().join(" "));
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
