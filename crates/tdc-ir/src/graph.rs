//! Native graph: concrete operators, ordered slots, one driver per parameter, and provenance.
mod check;
mod connectors;
pub use connectors::{Connectors, Seat, connector, in_order};
mod logical;
mod names;
mod rename;

pub use check::way;
pub use logical::LogicalDriver;
pub use names::{
    CLONE, CONTROLS, EMPTY, ENTER, EXPORTS, FLAG, INITIAL, INSIDE, LEAVE, NAMED, ROOT_NAME, TOX, UNDER, border, call, called, container,
    folder_of, inward, is_component, is_custom, is_root, is_state, outward, relative, resolve, valid_name, valid_path,
};
pub use rename::{exported, leaf, readdress};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::canon;
use tdc_syntax::diag::{Diagnostic, Res, Span};

pub const FORMAT: &str = "tdl.native/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wire {
    pub src: String,
    #[serde(default)]
    pub out: u32,
}

impl Wire {
    /// An input slot as snapshots and plans have it: `{"src": operator, "out": n}`, or null for an empty one.
    pub fn read(v: &Value) -> Option<Wire> {
        let out = v["out"].as_u64().unwrap_or(0);
        Some(Wire { src: v["src"].as_str()?.to_string(), out: out.try_into().unwrap_or(u32::MAX) })
    }
}

/// The single writer of one parameter. Modes stay separate: equal values never imply equal drivers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Driver {
    Constant {
        value: Value,
    },
    /// Operator reference held by an operator-valued parameter, by logical id.
    Reference {
        target: String,
    },
    /// Several operators in one parameter, in order. One alone is a `Reference`.
    References {
        targets: Vec<String>,
    },
    Expression {
        expr: String,
        #[serde(default)]
        reads: Vec<String>,
        /// Those of `reads` of which it reads only these parameters, and nothing that the operator gives.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, BTreeSet<String>>,
        source: String,
    },
    Bind {
        target: String,
        param: String,
    },
    /// Single-channel export from another operator.
    Export {
        source: String,
        channel: u32,
    },
    /// A driver in the form of the host, which the compiler does not interpret. Its logical value is the one that a snapshot shows.
    Opaque {
        raw: Value,
    },
    KeepObserved,
    ResetToDefault,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    /// Operator name inside the managed root. Inside a component it is a path, such as `leg/knee`.
    pub name: String,
    pub class: String,
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<String>,
    pub position: [i64; 2],
    #[serde(default)]
    pub inputs: Vec<Option<Wire>>,
    #[serde(default)]
    pub params: BTreeMap<String, Driver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub format: String,
    pub target: String,
    pub build: String,
    pub root: String,
    pub module: String,
    pub patch: String,
    pub policy: String,
    pub nodes: Vec<Node>,
    /// Operators outside the managed root that are only read: name to family.
    #[serde(default)]
    pub externals: BTreeMap<String, String>,
    pub outputs: Vec<(String, Vec<Wire>)>,
    /// Facts that no offline source confirms.
    #[serde(default)]
    pub unresolved: Vec<String>,
    /// Reasons why this graph cannot be exported or applied.
    #[serde(default)]
    pub blockers: Vec<Diagnostic>,
    /// One-shot events. Never executed by synchronization.
    #[serde(default)]
    pub pulses: Vec<(String, String)>,
    /// Operators that the compiler built for a value. It owns every parameter that it ever set on them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub generated: BTreeSet<String>,
    /// The In and Out operators that the compiler made for the connectors of components. An operator of the program may have an id that looks alike.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub edges: BTreeSet<String>,
    /// Components whose connectors stand in the order that the program gives, `:inputs`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ordered: BTreeSet<String>,
    /// Absent in the reference build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optimized: Option<Optimized>,
}

/// Field of an operator: id and key.
pub type Place = (String, String);

/// How the operators of an optimized graph relate to those of the reference build. Synchronization needs it to
/// decide what an edit of an operator means.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Optimized {
    /// Level and version of the rules, such as `O1/2`.
    pub ruleset: String,
    /// Operator to the other operators whose values it also computes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shared: BTreeMap<String, Vec<String>>,
    /// Fields of a combined operator that belong to an operator of the reference build.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fused: BTreeMap<String, BTreeMap<String, Place>>,
    /// Operators of the reference build that were not made, with the operator that computes their value now. Empty
    /// if there is none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved: BTreeMap<String, String>,
}

impl Optimized {
    /// Place of a field in the reference build.
    pub fn logical(&self, id: &str, key: &str) -> Place {
        self.fused.get(id).and_then(|f| f.get(key)).cloned().unwrap_or_else(|| (id.into(), key.into()))
    }
}

pub type Fields = BTreeMap<String, Value>;

pub const EXTERNAL: &str = "external:";

impl Node {
    /// Custom parameters that the program gives this operator, by name.
    pub fn own_params(&self) -> BTreeMap<String, tdc_schema::schema::Param> {
        match self.params.get(CONTROLS) {
            Some(Driver::Constant { value: Value::String(list) }) => tdc_schema::controls::definitions(list),
            _ => BTreeMap::new(),
        }
    }
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Name used in documents for a node or an external operator.
    pub fn name_of(&self, id: &str) -> String {
        id.strip_prefix(EXTERNAL).map_or_else(|| self.node(id).map_or_else(|| id.to_string(), |n| n.name.clone()), str::to_string)
    }

    pub fn fingerprint(&self) -> String {
        let mut v = serde_json::to_value(self).expect("serializable");
        let m = v.as_object_mut().expect("object");
        m.remove("blockers");
        // Bookkeeping for the merge. It follows from the program and does not describe the network.
        m.remove("generated");
        m.remove("edges");
        m.remove("ordered");
        canon::digest(&v)
    }

    /// Atomic fields of a node: the unit of comparison, merging and writing.
    pub fn fields(&self, n: &Node) -> Fields {
        let mut f = Fields::new();
        f.insert("class".into(), json!(n.class));
        f.insert("name".into(), json!(n.name));
        for (i, w) in n.inputs.iter().enumerate() {
            f.insert(format!("in.{i}"), serde_json::to_value(w).expect("serializable"));
        }
        for (k, d) in &n.params {
            if let Some(v) = d.logical() {
                f.insert(format!("par.{k}"), v);
            }
        }
        if let Some(c) = &n.content {
            f.insert("content".into(), json!(c.text));
        }
        f
    }

    /// Whether `fields` lists `key`, without building the others.
    pub fn has_field(&self, n: &Node, key: &str) -> bool {
        match key.split_once('.') {
            None => key == "class" || key == "name" || key == "content" && n.content.is_some(),
            Some(("in", _)) => (0..n.inputs.len()).any(|i| key == format!("in.{i}")),
            Some(("par", k)) => n.params.get(k).is_some_and(|d| !matches!(d, Driver::KeepObserved | Driver::ResetToDefault)),
            Some(_) => false,
        }
    }

    /// Where a field of the reference build is now.
    pub fn physical(&self, p: &Place) -> Option<Place> {
        let mut fused = self.optimized.iter().flat_map(|o| &o.fused);
        let moved = fused.find_map(|(id, f)| f.iter().find(|x| x.1 == p).map(|x| (id.clone(), x.0.clone())));
        moved.or_else(|| self.node(&p.0).filter(|n| self.has_field(n, &p.1)).map(|_| p.clone()))
    }

    pub fn all_fields(&self) -> BTreeMap<String, Fields> {
        self.nodes.iter().map(|n| (n.id.clone(), self.fields(n))).collect()
    }

    pub fn require_applicable(&self) -> Res<()> {
        self.blockers.first().map_or(Ok(()), |b| Err(Box::new(b.clone())))
    }
}

impl Driver {
    /// Comparable value of the driver, or `None` when it expresses no desired value.
    pub fn logical(&self) -> Option<Value> {
        let v = match self.clone() {
            Driver::Constant { value } => LogicalDriver::Constant { value },
            Driver::Reference { target } => LogicalDriver::Reference { target },
            Driver::References { targets } => LogicalDriver::References { targets },
            Driver::Expression { expr, .. } => LogicalDriver::Expression { expr },
            Driver::Bind { target, param } => LogicalDriver::Bind { target, param },
            Driver::Export { source, channel } => LogicalDriver::Export { source, channel: channel.into() },
            Driver::Opaque { raw } => LogicalDriver::Opaque { raw },
            Driver::KeepObserved | Driver::ResetToDefault => return None,
        };
        Some(v.json())
    }

    /// Inverse of `logical`. Values that no driver represents, and those that nobody can read, stay with the host.
    pub fn from_logical(v: &Value) -> Driver {
        LogicalDriver::read(v).map_or(Driver::KeepObserved, Driver::from)
    }

    /// Operators whose value or identity the driver uses.
    pub fn sources(&self) -> Vec<&str> {
        match self {
            Driver::Reference { target } | Driver::Bind { target, .. } => vec![target],
            Driver::References { targets } => targets.iter().map(String::as_str).collect(),
            Driver::Export { source, .. } => vec![source],
            Driver::Expression { reads, .. } => reads.iter().map(String::as_str).collect(),
            Driver::Constant { .. } | Driver::Opaque { .. } | Driver::KeepObserved | Driver::ResetToDefault => vec![],
        }
    }

    /// Follows the first channel of another operator, and nothing else. Such a driver may read an equal operator.
    pub fn follows(&self) -> Option<&str> {
        match self {
            Driver::Export { source, channel: 0 } => Some(source),
            Driver::Expression { reads, source, .. } if source == "channel" => reads.first().map(String::as_str),
            _ => None,
        }
    }

    pub fn is_code(&self) -> bool {
        matches!(self, Driver::Expression { .. } | Driver::Bind { .. } | Driver::Opaque { .. })
    }
}

/// Provenance of one physical field (or of a node when `field` is `None`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub physical: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Logical values that this field came from.
    pub logical: Vec<String>,
    pub spans: Vec<Span>,
    pub calls: Vec<Span>,
    pub macros: Vec<Span>,
    pub passes: Vec<String>,
    /// `unique_literal` when exactly one source literal can absorb an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OriginMap {
    /// SHA-256 of every source file the spans refer to.
    pub files: BTreeMap<String, String>,
    pub entries: Vec<Origin>,
    /// Logical values without a physical counterpart, with the reason.
    pub eliminated: Vec<(String, String)>,
}

impl OriginMap {
    /// Records of one operator. A field is `name`, `in.0`, `par.gain`, or a bare parameter name.
    pub fn find(&self, id: &str, field: Option<&str>) -> Vec<&Origin> {
        let with = |want: Option<&str>| -> Vec<&Origin> {
            self.entries
                .iter()
                .filter(|o| (o.physical == id || o.logical.iter().any(|l| l == id)) && (want.is_none() || o.field.as_deref() == want))
                .collect()
        };
        match (with(field), field) {
            (v, Some(f)) if v.is_empty() => with(Some(&format!("par.{f}"))),
            (v, _) => v,
        }
    }
}
