//! Exact change plans, their approval requirements, modeled application and read-back checks.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, ROOT_NEW, RootObject, Snapshot};
use tdc_ir::graph::{CONTROLS, FLAG, Fields, LogicalDriver, TOX, is_custom};
use tdc_schema::canon::{canonical, digest};
use tdc_schema::custom::Tox;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

mod approvals;
mod build;
mod model;
mod removal;
mod replace;
mod state;

use approvals::UNCHECKED;
pub use approvals::{check_policy, control_approvals};
pub use build::{Request, build};
pub use model::{apply_model, apply_one, names_after};
pub use removal::guard_contents;
pub use replace::carries;
pub use state::reopen;

pub const FORMAT: &str = "tdl.plan/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Operation {
    /// Marks an operator that a person made as one of the program. Nothing else about it changes.
    AdoptNode {
        id: String,
        expected_type: String,
        name: String,
        handle: Option<String>,
    },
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
            Operation::AdoptNode { id, .. }
            | Operation::CreateNode { id, .. }
            | Operation::RenameNode { id, .. }
            | Operation::SetParam { id, .. }
            | Operation::SetInput { id, .. }
            | Operation::SetContent { id, .. }
            | Operation::DeleteNode { id, .. } => id,
        }
    }

    pub fn class(&self) -> &str {
        match self {
            Operation::AdoptNode { expected_type, .. }
            | Operation::CreateNode { expected_type, .. }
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
pub(crate) fn split(v: Option<&Value>) -> (String, Value) {
    let (mode, payload) = match v.and_then(LogicalDriver::read) {
        Some(l) => l.split(),
        None => (v.and_then(|v| v["mode"].as_str()).unwrap_or("unknown"), Value::Null),
    };
    (mode.to_string(), payload)
}

fn join(mode: &str, p: &Value) -> Value {
    LogicalDriver::join(mode, p).map_or_else(|| json!({"mode": mode}), |l| l.json())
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
    /// Digests of the contents that go with an operator that this plan removes, by name. The revision does not cover them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub content: BTreeMap<String, String>,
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
    pub root_object: Option<RootObject>,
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
    /// Components of people that the snapshot of this plan shows from inside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened: Vec<String>,
}

pub fn default_value() -> Value {
    LogicalDriver::Default.json()
}

/// Present value of a switch that the program did not manage so far.
pub fn switch(flags: &BTreeMap<String, bool>, looks: &BTreeMap<String, String>, key: &str) -> Option<Value> {
    let name = key.strip_prefix("par.")?.strip_prefix(FLAG)?;
    let value = flags.get(name).map(|v| json!(v)).or_else(|| looks.get(name).map(|v| json!(v)))?;
    Some(LogicalDriver::Constant { value }.json())
}

/// Observed value of a field: a listed value, a known default, or unknown.
pub fn observed(o: &Object, f: &Fields, key: &str) -> Option<Value> {
    f.get(key)
        .cloned()
        .or_else(|| switch(&o.flags, &o.looks, key))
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

impl Plan {
    pub fn hash(&self) -> String {
        digest(&serde_json::to_value(self).expect("serializable"))
    }

    /// Operators of people that this plan takes over, logical id and name.
    pub fn adopted(&self) -> Vec<(String, String)> {
        let one = |o: &Operation| if let Operation::AdoptNode { id, name, .. } = o { Some((id.clone(), name.clone())) } else { None };
        self.operations.iter().filter_map(one).collect()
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
                Operation::AdoptNode { .. } => "adopt",
                Operation::CreateNode { .. } => "create",
                Operation::DeleteNode { .. } => "delete",
                Operation::RenameNode { .. } => "rename",
                Operation::SetParam { .. } => "set",
                Operation::SetInput { .. } => "wire",
                Operation::SetContent { .. } => "text",
            };
            *m.entry(k).or_default() += 1;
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
        let (ids, owned) = (live.ids(), live.owned());
        let replaced = self.replaced();
        let mut out = vec![];
        // A component that the plan had to create first gets its handle only now.
        let created = match (&self.root_object, &live.root_object) {
            (Some(p), Some(l)) => p.handle == ROOT_NEW && p.owner == l.owner,
            _ => false,
        };
        if self.root_object != live.root_object && !created {
            out.push("the managed component is a different object".into());
        }
        for (id, want) in &self.result {
            let Some(o) = owned.get(id.as_str()) else {
                out.push(format!("{id} is missing"));
                continue;
            };
            out.extend(self.wrong_object(id, o, replaced.contains(id)));
            let have = live.fields(o, &ids, t);
            for (k, v) in want.iter().filter(|w| !t.is_personal(w.0)) {
                let x = observed(o, &have, k);
                if x.as_ref().map(canonical) != Some(canonical(v)) {
                    out.push(format!("{id}.{k}: expected {v}, observed {}", x.unwrap_or(Value::Null)));
                }
            }
        }
        out.extend(self.removed.iter().filter(|id| owned.contains_key(id.as_str())).map(|id| format!("{id} still exists")));
        out
    }

    /// Says so if `o` is not the object that the plan was made for, or created. `replaced` gives it a new handle.
    fn wrong_object(&self, id: &str, o: &Object, replaced: bool) -> Option<String> {
        let Some(p) = self.preconditions.get(id) else {
            let created = self.operations.iter().any(|x| matches!(x, Operation::CreateNode { id: new, .. } if new == id));
            return (!created).then(|| format!("the plan does not record which object {id} was"));
        };
        let other = p.handle != o.handle && !replaced || p.class != o.class || p.owner != o.owner;
        other.then(|| format!("{id} is a different object"))
    }

    /// Files that this plan loads, as path and hash.
    pub fn loads(&self) -> BTreeSet<(String, String)> {
        let read = |v: &Value| Tox::read(v.as_str()?);
        let one = |o: &Operation| match o {
            Operation::CreateNode { params, .. } => read(&params.get(TOX)?["value"]),
            Operation::SetParam { field, before, after, .. } if field == TOX => {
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
        let read = |v: &Value| Tox::read(v.as_str()?).map(|x| x.1);
        let one = |o: &Operation| match o {
            Operation::SetParam { id, field, before, after, .. } if field == TOX && read(before) != read(after) => Some(id.clone()),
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

    /// Controls that the program starts to set or drive, by component. Until now their positions belonged to a person.
    pub fn taken_controls(&self) -> BTreeSet<(String, String)> {
        let one = |o: &Operation| match o {
            Operation::SetParam { id, field, before_mode, .. }
                if is_custom(field)
                    && before_mode.as_deref() == Some("default")
                    && !self.result[id].contains_key(&format!("par.{TOX}")) =>
            {
                Some((id.clone(), field.clone()))
            }
            _ => None,
        };
        self.operations.iter().filter_map(one).collect()
    }

    /// New list of controls per component, or null where all of them go, and the present one where the program takes a position over.
    pub fn control_lists(&self) -> BTreeMap<String, Value> {
        let one = |o: &Operation| match o {
            Operation::CreateNode { id, params, .. } => params.get(CONTROLS).map(|v| (id.clone(), v["value"].clone())),
            Operation::SetParam { id, field, mode, after, .. } if field == CONTROLS => {
                Some((id.clone(), if mode == "constant" { after.clone() } else { Value::Null }))
            }
            _ => None,
        };
        let now = |id: String| {
            let list = self.result[&id].get(&format!("par.{CONTROLS}"))?["value"].clone();
            Some((id, list))
        };
        let mut lists: BTreeMap<String, Value> = self.taken_controls().into_iter().filter_map(|(id, _)| now(id)).collect();
        lists.extend(self.operations.iter().filter_map(one));
        lists
    }
}
