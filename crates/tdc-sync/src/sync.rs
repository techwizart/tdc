//! Three-way synchronization: author intent, confirmed base and live observation.
//! Every scalar decision is taken by the verified kernel function `resolve_field`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::Snapshot;
use tdc_ir::graph::{Driver, Graph};
use tdc_optimizer::{OptLevel, Options};
use tdc_schema::schema::Target;
use tdc_syntax::diag::Diagnostic;

mod adopt;
mod base;
mod fields;
mod merge;
mod names;
mod others;
mod overrides;
mod restore;
mod sides;

pub use adopt::{Adoption, adopt, roots};
pub(crate) use adopt::{borders, made_by, openable};
pub use base::{Base, Known};
pub use merge::merge;
use overrides::INPUTS;
pub use overrides::{Override, Overrides};

/// The program with the connectors of its components where they are already: as in the program that was sent last, else as in the network.
/// Every plan starts from it, so that a new reader changes no wire that others use.
pub fn steady(author: &Graph, before: Option<&Graph>, live: &Snapshot, t: &Target) -> Graph {
    let mut g = author.clone();
    g.keep_connectors(t, &|n| {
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

    /// What a person can do about it, where the choices alone do not say that.
    pub fn help(&self) -> Option<String> {
        let id = &self.id;
        let other = |v: &Value| Some((v["name"].as_str()?.to_string(), v["class"].as_str().unwrap_or("operator").to_string()));
        Some(match (self.reason.as_str(), other(&self.live)) {
            ("name_taken", Some((name, class))) if self.source["class"] == class.as_str() => format!(
                "a {class} that no program manages has the name {name} there. `tdl plan --adopt {name}` shows what it means to take it over; or give yours \
                 another `:id` or `:named`, or rename theirs in TouchDesigner"
            ),
            ("name_taken", Some((name, class))) => format!(
                "a {class} that no program manages has the name {name} there, and the program wants a {} with it. Give yours another `:id` or `:named`, or \
                 rename theirs in TouchDesigner",
                self.source["class"].as_str().unwrap_or("operator")
            ),
            ("identity", _) if self.live.is_string() => format!(
                "it was replaced by another object since the last send. Look at it, then go on with `tdl sync adopt --confirm-session SESSION`, after a \
                 replacement within the session with `--replaced {id}` as well"
            ),
            ("identity", Some((name, _))) if self.base.is_null() => format!(
                "{name} carries the mark of this project, but its last state is not known here, for example because `.tdl` was deleted or the project was \
                 sent from another computer. `tdl plan --adopt {name}` shows what going on with it means"
            ),
            ("identity", Some((name, class))) => format!(
                "the operator is gone, and {name}, a {class} of somebody else, stands in its place. Rename or delete that one, or take it over with `tdl plan \
                 --adopt {name}`"
            ),
            ("protected", _) if self.field.as_deref() == Some("class") => format!(
                "an operator cannot change its class and keep its identity. Give the new one another `let` name or `:id`: the plan then makes it and asks \
                 before it removes {id}"
            ),
            ("delete_edit", _) if self.live.is_null() => format!(
                "somebody deleted it, and the program changed it since. `tdl sync resolve {id} source` makes it again, `live` leaves it deleted"
            ),
            ("delete_edit", _) => format!(
                "somebody changed it since the last send, or TouchDesigner itself did, and the program has no use for it any more. `tdl sync resolve {id} source` removes it"
            ),
            ("invalid_result", _) if self.live["deleted"].as_array().is_some_and(|d| !d.is_empty()) => {
                let all: Vec<&str> = self.live["deleted"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                format!(
                    "the program needs what was deleted by hand. To make it again: `tdl sync resolve {} source`",
                    all.join(" source`, `tdl sync resolve ")
                )
            }
            ("invalid_result", _) => {
                let all: Vec<String> = self.live["manual"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|x| x.replacen('#', " ", 1))
                    .collect();
                let closes: Vec<&str> = self.live["closes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                if all.is_empty() && !closes.is_empty() {
                    return Some(format!(
                        "the program does not manage {}: change it in TouchDesigner, or let the program read something else",
                        closes.join(", ")
                    ));
                }
                if all.is_empty() {
                    return None;
                }
                format!(
                    "the program and what was changed by hand do not fit together. To take the program there: `tdl sync release {}`",
                    all.join("`, `tdl sync release ")
                )
            }
            _ => return None,
        })
    }

    pub fn diagnostic(&self) -> Box<Diagnostic> {
        let d = self.said();
        match self.help().filter(|_| d.fixes.is_empty()) {
            Some(h) => d.fix(h, None),
            None => d,
        }
    }

    fn said(&self) -> Box<Diagnostic> {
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
