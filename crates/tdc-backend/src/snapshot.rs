//! Observed host state: identity, ownership, drivers and completeness. Nothing here evaluates host code.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_ir::graph::{EXTERNAL, Fields, UNDER, called, valid_path};
use tdc_schema::canon;
use tdc_schema::schema::{ParKind, Target};
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const FORMAT: &str = "tdl.snapshot/1";
/// Versions of the hashed projection. Changing the projection needs another string. The second one leaves out what operators hold as text, so a
/// script that goes on writing into a table makes no plan stale; the host compares each content that a plan promises, writes or removes.
pub const PROJECTIONS: [&str; 2] = ["tdl.projection/1", "tdl.projection/2"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub name: String,
    pub class: String,
    /// Instance identity inside one host session. Absent when the host cannot show it.
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub logical_id: Option<String>,
    /// Ordered input slots with operator names: `{"src": name, "out": n}` or null.
    #[serde(default)]
    pub inputs: Vec<Value>,
    /// Driver descriptions as the host reports them.
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    /// True when a parameter that is not listed is known to hold its default.
    #[serde(default)]
    pub defaults_observed: bool,
    #[serde(default)]
    pub content: Option<String>,
    /// Consumers outside the managed set. `None` means that nobody checked.
    #[serde(default)]
    pub consumers: Option<Vec<String>>,
    /// Switches as they stand now, by the name of the host. Those that the program manages are fields in `params` too; the others are not
    /// hashed, because a program that does not name them does not depend on them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flags: BTreeMap<String, bool>,
    /// Custom parameters of a component from a file: their kind, whether somebody moved them, who reads them. Not hashed; the host looks again
    /// before it replaces the component.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub interface: BTreeMap<String, Value>,
    /// True when operators appeared or went inside a component from a file. That is no edit of the program.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inside_changed: bool,
    /// Digest of the names inside a component from a file. A plan that removes the component names it, so that nothing goes unseen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
    /// Sampled values. Never compared and never hashed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub evaluated: BTreeMap<String, Value>,
    /// Data that this version cannot interpret. Preserved and never rewritten.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub opaque: Value,
    #[serde(default)]
    pub position: Option<[f64; 2]>,
}

/// Entry in `Object::opaque` that says why `content` does not tell everything about the cells of a table, or nothing at all.
const CELLS: &str = "cells";

impl Object {
    /// Why nobody can say what the operator holds, if it holds something that the host did not tell.
    pub fn unread(&self) -> Option<&str> {
        self.opaque[CELLS].as_str().filter(|_| self.content.is_none())
    }

    /// Why the content does not say where a cell begins and ends.
    pub fn odd_cells(&self) -> Option<&str> {
        self.opaque[CELLS].as_str().filter(|_| self.content.is_some())
    }
}

/// Handle of a managed component that does not exist yet. The host creates it with the first plan.
pub const ROOT_NEW: &str = "new";

/// Identity of the component that holds the managed operators. Creation is authorized against it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RootObject {
    pub handle: String,
    pub owner: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: String,
    /// What the host hashes. Absent for the first projection. Every host takes the first one from a client that does not know a later one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<String>,
    pub build: String,
    /// Operating system family of the host, when it reports one. The same build differs between platforms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub root: String,
    pub project: String,
    pub session: String,
    /// False when part of the root was not readable. Absence then proves nothing.
    pub complete: bool,
    /// True when identities were invented from names, for example from a document.
    #[serde(default)]
    pub synthetic_identity: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_object: Option<RootObject>,
    pub objects: Vec<Object>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub opaque: Value,
}

pub type Ids = BTreeMap<String, String>;

/// Tag that marks an operator as managed by one project.
pub fn owner_tag(project: &str) -> String {
    format!("tdl:{project}")
}

impl Snapshot {
    pub fn empty(root: &str, project: &str, session: &str, build: &str) -> Snapshot {
        Snapshot {
            format: FORMAT.into(),
            projection: None,
            build: build.into(),
            platform: None,
            root: root.into(),
            project: project.into(),
            session: session.into(),
            complete: true,
            synthetic_identity: false,
            root_object: None,
            objects: vec![],
            opaque: Value::Null,
        }
    }

    pub fn parse(text: &str) -> Res<Snapshot> {
        let s: Snapshot = serde_json::from_str(text).map_err(|e| Diagnostic::error("E701", format!("invalid snapshot: {e}")))?;
        s.validate()?;
        Ok(s)
    }

    pub fn validate(&self) -> Res<()> {
        if self.format != FORMAT {
            return err("E701", format!("unsupported snapshot format {}", self.format));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut handles = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        for o in &self.objects {
            if !names.insert(&o.name) {
                return err("E701", format!("snapshot lists operator {} twice", o.name));
            }
            if o.handle.as_ref().is_some_and(|h| !handles.insert(h)) {
                return err("E712", format!("handle of {} is not unique", o.name));
            }
            if o.logical_id.as_ref().is_some_and(|h| !ids.insert(h)) {
                return err("E712", format!("logical id of {} is claimed twice, for example after a copy", o.name));
            }
        }
        Ok(())
    }

    pub fn object(&self, name: &str) -> Option<&Object> {
        self.objects.iter().find(|o| o.name == name)
    }

    /// Hash of the state that a write depends on. Session, samples and layout are excluded.
    pub fn revision(&self) -> String {
        let second = self.projection.as_deref() == Some(PROJECTIONS[1]);
        let mut objects: Vec<&Object> = self.objects.iter().collect();
        objects.sort_by(|a, b| a.name.cmp(&b.name));
        let rows: Vec<Value> = objects
            .iter()
            .map(|o| {
                let mut row = json!({"name": o.name, "class": o.class, "handle": o.handle, "owner": o.owner, "logical_id": o.logical_id,
                    "inputs": o.inputs, "params": o.params, "defaults_observed": o.defaults_observed,
                    "consumers": o.consumers, "opaque": o.opaque});
                if !second {
                    row["content"] = json!(o.content);
                } else if let Some(m) = row["opaque"].as_object_mut()
                    && m.remove(CELLS).is_some()
                    && m.is_empty()
                {
                    row["opaque"] = Value::Null;
                }
                row
            })
            .collect();
        let mut projection = json!({"projection": PROJECTIONS[usize::from(second)], "build": self.build, "root": self.root, "project": self.project,
            "complete": self.complete, "synthetic": self.synthetic_identity, "root_object": self.root_object, "objects": rows});
        // Hosts that report no platform keep their earlier revisions.
        if let Some(p) = &self.platform {
            projection["platform"] = json!(p);
        }
        canon::digest(&projection)
    }

    /// Name to logical id. Operators without a confirmed logical id belong to the user.
    pub fn ids(&self) -> Ids {
        let owner = owner_tag(&self.project);
        self.objects
            .iter()
            .map(|o| {
                let id = o.logical_id.clone().filter(|_| self.synthetic_identity || o.owner.as_ref() == Some(&owner));
                (o.name.clone(), id.unwrap_or_else(|| format!("{EXTERNAL}{}", o.name)))
            })
            .collect()
    }

    /// Logical fields of one object, comparable with `Graph::fields`.
    pub fn fields(&self, o: &Object, ids: &Ids, t: &Target) -> Fields {
        let mut f = Fields::new();
        f.insert("class".into(), json!(o.class));
        f.insert("name".into(), json!(o.name));
        let id = |n: &str| ids.get(local(n, &self.root)).cloned().unwrap_or_else(|| format!("{EXTERNAL}{n}"));
        for (i, w) in o.inputs.iter().enumerate() {
            let v = w["src"].as_str().map_or(Value::Null, |s| json!({"src": id(s), "out": w["out"].as_u64().unwrap_or(0)}));
            f.insert(format!("in.{i}"), v);
        }
        for (k, v) in &o.params {
            let kind = match k.as_str() {
                UNDER => Some(ParKind::Ref(vec!["COMP".into()])),
                _ => t.catalog.classes.get(&o.class).filter(|c| c.params.contains_key(k)).map(|_| t.kind(&o.class, k)),
            };
            f.insert(format!("par.{k}"), self.driver(&o.name, v, kind, ids, t.several(&o.class, k)));
        }
        if let Some(c) = &o.content {
            f.insert("content".into(), json!(c));
        }
        f
    }

    /// `several` says that a reference may hold more than one operator, or a pattern, which stays a text.
    fn driver(&self, at: &str, v: &Value, kind: Option<ParKind>, ids: &Ids, several: bool) -> Value {
        let known = |n: &str| ids.get(local(n, &self.root)).cloned();
        let id = |n: &str| known(n).unwrap_or_else(|| format!("{EXTERNAL}{n}"));
        match v["mode"].as_str() {
            Some("constant") => match (kind, &v["value"]) {
                (Some(ParKind::Ref(_)), Value::String(s)) if several && tdc_schema::resolve::is_pattern(s) => {
                    json!({"mode": "constant", "value": s})
                }
                (Some(ParKind::Ref(_)), Value::String(s)) if several && s.split_whitespace().count() > 1 => {
                    json!({"mode": "references", "targets": s.split_whitespace().map(id).collect::<Vec<_>>()})
                }
                (Some(ParKind::Ref(_)), Value::String(s)) if !s.is_empty() => json!({"mode": "reference", "target": id(s)}),
                (Some(ParKind::Bool), x @ Value::Number(_)) => json!({"mode": "constant", "value": tdc_schema::resolve::switch(x)}),
                (_, x) => json!({"mode": "constant", "value": x}),
            },
            Some("expression") => json!({"mode": "expression", "expr": v["expr"]}),
            Some("bind") => bind(at, v, &known),
            Some("export") => match v["source"].as_str() {
                Some(s) => json!({"mode": "export", "source": id(s), "channel": v["channel"].as_u64().unwrap_or(0)}),
                None => json!({"mode": "opaque", "raw": v}),
            },
            _ => json!({"mode": "opaque", "raw": v}),
        }
    }

    pub fn observe(&self, t: &Target) -> BTreeMap<String, Fields> {
        let ids = self.ids();
        self.objects.iter().map(|o| (ids[&o.name].clone(), self.fields(o, &ids, t))).collect()
    }

    /// Logical id of an object, if nobody doubts it.
    pub fn by_logical<'a>(&self, o: &'a Object) -> Option<&'a str> {
        o.logical_id.as_deref().filter(|_| self.synthetic_identity || o.owner.as_ref() == Some(&owner_tag(&self.project)))
    }

    /// Object that carries a logical id, if its ownership is confirmed (or the snapshot is synthetic).
    pub fn by_id(&self, id: &str) -> Option<&Object> {
        let owner = owner_tag(&self.project);
        self.objects.iter().find(|o| o.logical_id.as_deref() == Some(id) && (self.synthetic_identity || o.owner.as_ref() == Some(&owner)))
    }
}

/// Logical form of a bind of the operator named `at`, however it is written; `bound` in `bridge/form.py` is the same. `known` gives the id of an operator by its name. One that names no single parameter of an
/// operator stays as the host wrote it.
pub fn bind(at: &str, v: &Value, known: &dyn Fn(&str) -> Option<String>) -> Value {
    let one = || {
        let (op, param) = v["expr"].as_str()?.split_once(".par.")?;
        let name = called(at, op)?;
        let outside = || valid_path(name.strip_prefix('/').unwrap_or(&name)).then(|| format!("{EXTERNAL}{name}"));
        let plain = !param.is_empty() && param.chars().all(|c| c.is_ascii_alphanumeric());
        plain.then_some((known(&name).or_else(outside)?, param))
    };
    match one() {
        Some((id, p)) => json!({"mode": "bind", "target": id, "param": p}),
        None => json!({"mode": "opaque", "raw": v}),
    }
}

/// Name of an operator from the root, for a name or a full path.
pub fn local<'a>(name: &'a str, root: &str) -> &'a str {
    name.strip_prefix(root).and_then(|r| r.strip_prefix('/')).unwrap_or(name)
}

/// Host form of a logical driver value of an operator directly in the root. `name` maps logical ids to operator names.
pub fn physical(v: &Value, name: &dyn Fn(&str) -> String) -> Value {
    physical_at("", v, name)
}

/// Host form of a logical driver value of the operator named `at`. Values name operators from the root, code from `at`.
pub fn physical_at(at: &str, v: &Value, name: &dyn Fn(&str) -> String) -> Value {
    let text = |k: &str| name(v[k].as_str().unwrap_or_default());
    match v["mode"].as_str() {
        Some("reference") => json!({"mode": "constant", "value": text("target")}),
        Some("references") => {
            let all = v["targets"].as_array().into_iter().flatten().map(|t| name(t.as_str().unwrap_or_default()));
            json!({"mode": "constant", "value": all.collect::<Vec<_>>().join(" ")})
        }
        Some("bind") => {
            json!({"mode": "bind", "expr": format!("{}.par.{}", tdc_ir::graph::call(at, &text("target")), v["param"].as_str().unwrap_or_default())})
        }
        Some("export") => json!({"mode": "export", "source": text("source"), "channel": v["channel"]}),
        Some("opaque") => v["raw"].clone(),
        _ => v.clone(),
    }
}
