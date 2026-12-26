//! Manual deltas relative to the program, and how they are applied to it.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_ir::graph::{Content, Driver, EXTERNAL, Graph, Node, Wire};
use tdc_schema::schema::Target;
use tdc_types::types::FAMILIES;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Override {
    pub value: Value,
    #[serde(default)]
    pub pin: bool,
}

/// Manual deltas relative to the author graph. Stored in Git, keyed by logical id and field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overrides {
    #[serde(default)]
    pub fields: BTreeMap<String, BTreeMap<String, Override>>,
    /// Author nodes that were deliberately deleted by hand.
    #[serde(default)]
    pub tombstones: BTreeSet<String>,
}

impl Overrides {
    pub fn get(&self, id: &str, key: &str) -> Option<&Override> {
        self.fields.get(id)?.get(key)
    }

    pub fn set(&mut self, id: &str, key: &str, value: Value, pin: bool) {
        self.fields.entry(id.into()).or_default().insert(key.into(), Override { value, pin });
    }

    /// Gives a field back to the author. Returns whether an entry existed.
    pub fn release(&mut self, id: &str, key: &str) -> bool {
        let Some(f) = self.fields.get_mut(id) else { return false };
        let hit = f.remove(key).is_some();
        if f.is_empty() {
            self.fields.remove(id);
        }
        hit
    }

    pub fn count(&self) -> usize {
        self.fields.values().map(BTreeMap::len).sum()
    }

    pub fn pins(&self) -> usize {
        self.fields.values().flat_map(BTreeMap::values).filter(|o| o.pin).count()
    }

    /// Applies the deltas to an author graph. Deltas for fields that the author no longer controls are ignored.
    pub fn apply(&self, author: &Graph) -> Graph {
        let mut g = author.clone();
        g.nodes.retain(|n| !self.tombstones.contains(&n.id));
        // The host knows nothing of the outputs of a program, so one that somebody deleted there is none any more.
        for (_, wires) in &mut g.outputs {
            wires.retain(|w| !self.tombstones.contains(&w.src));
        }
        g.outputs.retain(|o| !o.1.is_empty() || author.outputs.iter().any(|a| a.0 == o.0 && a.1.is_empty()));
        for n in &mut g.nodes {
            for (k, o) in self.fields.get(&n.id).into_iter().flatten() {
                set_field(n, k, &o.value);
            }
        }
        g.follow_names(author, true);
        g
    }
    /// The same in a network where people work as well. A wire that somebody led from an operator of their own starts outside of the program, which
    /// the graph then says like the program does with `external`.
    pub fn apply_in(&self, author: &Graph, live: &Snapshot, t: &Target) -> Graph {
        let mut g = self.apply(author);
        let wires = g.nodes.iter().flat_map(|n| n.inputs.iter().flatten()).map(|w| w.src.as_str());
        let named = g.nodes.iter().flat_map(|n| n.params.values()).flat_map(Driver::sources);
        let outside = wires.chain(named).filter_map(|id| id.strip_prefix(EXTERNAL)).filter(|n| !g.externals.contains_key(*n));
        let more: Vec<(String, String)> = outside.filter_map(|n| Some((n.to_string(), family(live.object(n)?, t)))).collect();
        g.externals.extend(more);
        g
    }

    /// The manual values of one operator, or of all, as `tdl sync` names them. Nothing if there are none.
    pub(super) fn addresses(&self, id: Option<&str>) -> Option<Vec<String>> {
        let all = self.fields.iter().filter(|x| id.is_none_or(|id| id == x.0));
        let v: Vec<String> = all.flat_map(|(id, f)| f.keys().map(move |k| super::address(id, Some(k)))).collect();
        (!v.is_empty()).then_some(v)
    }

    /// Lets go of wires that a person led from operators that are gone since then. They cannot come back, so the wires of the program hold.
    pub(crate) fn drop_lost(&mut self, author: &Graph, live: &Snapshot) -> Vec<String> {
        let gone = |n: &str| !n.starts_with('/') && !author.externals.contains_key(n) && live.object(n).is_none();
        let mut lost = vec![];
        for (id, fields) in self.fields.iter().filter(|_| live.complete) {
            for (k, o) in fields.iter().filter(|f| f.0 == INPUTS || f.0.starts_with("in.")) {
                lost.extend(others(&o.value).into_iter().find(|n| gone(n)).map(|n| (id.clone(), k.clone(), n)));
            }
        }
        let note = |(id, k, n): (String, String, String)| {
            self.release(&id, &k);
            format!("{id}#{k} was led from {n} by hand; that operator is gone, so the wire of the program holds again")
        };
        lost.into_iter().map(note).collect()
    }
}

/// Operators outside the program in one wire or in a list of them.
pub(super) fn others(wires: &Value) -> Vec<String> {
    let one = |w: &Value| Some(w["src"].as_str()?.strip_prefix(EXTERNAL)?.to_string());
    match wires.as_array() {
        Some(all) => all.iter().filter_map(one).collect(),
        None => one(wires).into_iter().collect(),
    }
}

pub(super) fn family(o: &Object, t: &Target) -> String {
    let known = t.catalog.classes.get(&o.class).map(|c| c.family.clone());
    known.or_else(|| FAMILIES.iter().find(|f| o.class.ends_with(**f)).map(|f: &&str| f.to_string())).unwrap_or_else(|| "OP".into())
}

/// Whole input list as one value, used when slot counts differ.
pub(super) const INPUTS: &str = "inputs";

pub(super) fn set_field(n: &mut Node, key: &str, v: &Value) {
    let wire = |v: &Value| Option::<Wire>::deserialize(v).unwrap_or(None);
    if let Some(p) = key.strip_prefix("par.") {
        n.params.insert(p.into(), Driver::from_logical(v));
    } else if key == INPUTS {
        n.inputs = v.as_array().into_iter().flatten().map(wire).collect();
    } else if let Some(i) = key.strip_prefix("in.").and_then(|s| s.parse::<usize>().ok()) {
        while n.inputs.len() <= i {
            n.inputs.push(None);
        }
        n.inputs[i] = wire(v);
    } else if key == "name" {
        n.name = v.as_str().unwrap_or(&n.name).to_string();
    } else if key == "content" {
        let text = v.as_str().unwrap_or_default().to_string();
        let asset = n.content.take().and_then(|c| c.asset);
        n.content = Some(Content { sha256: tdc_schema::canon::sha256_hex(text.as_bytes()), text, asset });
    }
}
