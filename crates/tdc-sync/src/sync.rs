//! Three-way synchronization: author intent, confirmed base and live observation.
//! Every scalar decision is taken by the verified kernel function `resolve_field`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::Snapshot;
use tdc_ir::graph::{Driver, Graph};
use tdc_optimizer::{OptLevel, Options};
use tdc_syntax::diag::{Diagnostic, Res};

mod base;
mod fields;
mod merge;
mod names;
mod overrides;
mod sides;

pub use base::{Base, Known};
pub use merge::merge;
use overrides::INPUTS;
pub use overrides::{Override, Overrides};

/// The program with the connectors of its components where they are already: as in the program that was sent last, else as in the network.
/// Every plan starts from it, so that a new reader changes no wire that others use.
pub fn steady(author: &Graph, before: Option<&Graph>, live: &Snapshot) -> Graph {
    let mut g = author.clone();
    g.keep_connectors(&|n| {
        let key = n.params.keys().next()?;
        if let Some(b) = before.and_then(|b| b.node(&n.id)) {
            return match b.params.get(key)? {
                Driver::Constant { value } => value.as_f64(),
                _ => None,
            };
        }
        let o = live.by_id(&n.id)?;
        // A setting that a host does not list holds its default, the first place.
        o.params.get(key).map_or(Some(0.0), |v| v["value"].as_f64())
    });
    g
}

/// What the optimizer has to know about manual work and about the confirmed network. It has to start from the same state as the merge: with a
/// base its overrides count and the decisions about it, without one only `own`, the overrides from a file that no network confirmed yet.
pub fn optimizer_options(level: OptLevel, own: Option<&Overrides>, base: Option<&Base>, decisions: &Decisions) -> Options {
    let mut o = Options { level, ..Default::default() };
    if level == OptLevel::O0 {
        return o;
    }
    let own = own.filter(|_| base.is_none());
    let was = base.and_then(|b| b.author.optimized.as_ref());
    // Operators with a manual value. A new name alone says nothing about the value.
    let mut valued = BTreeSet::new();
    for x in own.into_iter().chain(base.map(|b| &b.overrides)) {
        valued.extend(x.tombstones.iter().cloned());
        for (id, fields) in &x.fields {
            // The value belongs to an operator that was combined with this one.
            valued.extend(was.iter().flat_map(|w| fields.keys().filter(|k| *k != "name").map(|k| w.logical(id, k).0)));
            if fields.keys().any(|k| k == INPUTS || k.starts_with("in.")) {
                o.fixed.insert(id.clone());
            }
            if fields.keys().all(|k| k == "name") {
                o.named.insert(id.clone());
            } else {
                valued.insert(id.clone());
            }
        }
    }
    // A person gave a manual value to this one operator, so it needs an operator of its own.
    for (address, _) in decisions.iter().filter(|d| base.is_some() && *d.1 != Choice::Source) {
        valued.insert(address.split_once('#').map_or(address.as_str(), |x| x.0).to_string());
    }
    o.named.retain(|id| !valued.contains(id));
    o.protected = valued;
    o.protected.extend(o.named.iter().cloned());
    let Some(b) = base else { return o };
    o.existing = b.author.nodes.iter().map(|n| n.id.clone()).collect();
    o.merged = was.map(|w| w.moved.clone()).unwrap_or_default();
    let program = b.overrides.apply(&b.author);
    for n in &program.nodes {
        if b.by_hand(n, &program.fields(n)) {
            o.fixed.insert(n.id.clone());
        }
    }
    o
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Take the program value and drop the manual one.
    Source,
    /// Keep the observed value as an override.
    Live,
    /// Keep the observed value and protect it from later program changes.
    Pin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    pub code: String,
    /// divergent, source_masked, pin_edited, protected, unreadable, delete_edit, shared, identity or invalid_result.
    pub reason: String,
    pub id: String,
    pub field: Option<String>,
    pub base: Value,
    pub source: Value,
    pub live: Value,
    pub choices: Vec<Choice>,
    /// Other values that the same operator computes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<String>,
}

impl Conflict {
    /// Address accepted by `tdl sync resolve`.
    pub fn address(&self) -> String {
        address(&self.id, self.field.as_deref())
    }

    pub fn diagnostic(&self) -> Box<Diagnostic> {
        if !self.shares.is_empty() {
            let m = format!("{} was changed by hand, but this operator also computes {}", self.address(), self.shares.join(", "));
            return Diagnostic::error(&self.code, m)
                .path(&self.id)
                .fix("choose `live` to give the edit to this value alone, or `source` to discard it", None);
        }
        if self.reason == "unreadable" {
            let m = format!("{} holds more than a snapshot can show, so nobody can say what the program would replace", self.address());
            return Diagnostic::error(&self.code, m)
                .path(&self.id)
                .fix("make the table smaller by hand, or take `:content` out of the program", None);
        }
        Diagnostic::error(
            &self.code,
            format!("{} conflict at {}: base {}, source {}, live {}", self.reason, self.address(), self.base, self.source, self.live),
        )
        .path(&self.id)
    }
}

fn address(id: &str, field: Option<&str>) -> String {
    field.map_or_else(|| id.to_string(), |f| format!("{id}#{f}"))
}

pub type Decisions = BTreeMap<String, Choice>;

#[derive(Clone, Debug)]
pub struct Merged {
    pub graph: Graph,
    /// The program as it was compared, with connectors that keep their places. It is what a new base has to hold.
    pub author: Graph,
    pub overrides: Overrides,
    pub conflicts: Vec<Conflict>,
    pub deletes: BTreeSet<String>,
    pub notes: Vec<String>,
}

impl Merged {
    pub fn require_clean(&self) -> Res<()> {
        self.conflicts.first().map_or(Ok(()), |c| Err(c.diagnostic()))
    }
}
