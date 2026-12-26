//! Manual deltas relative to the program, and how they are applied to it.
use super::names::{leaf, readdress};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::{Content, Driver, Graph, Node, Wire, container};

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
        for n in &mut g.nodes {
            for (k, o) in self.fields.get(&n.id).into_iter().flatten() {
                set_field(n, k, &o.value);
            }
        }
        let new = rename_contents(&mut g);
        reprint_names(&mut g, author, &new);
        g
    }
}

/// Generated expressions print operator names, so a renamed source is printed again.
fn reprint_names(g: &mut Graph, author: &Graph, new: &BTreeMap<String, String>) {
    let old: BTreeMap<&str, &str> = author.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect();
    if !old.iter().any(|(id, a)| new.get(*id).is_some_and(|b| a != b)) {
        return;
    }
    for n in &mut g.nodes {
        let (from, to) = (old[n.id.as_str()], n.name.as_str());
        for d in n.params.values_mut() {
            let Driver::Expression { expr, reads, source, .. } = d else { continue };
            // An opaque one does not say what it reads, so every name in it may be meant.
            let any = |x: &str| old.iter().filter(|_| source == "opaque").find(|o| *o.1 == x).map(|o| o.0.to_string());
            let at = |x: &str| {
                reads.iter().find(|r| old.get(r.as_str()) == Some(&x)).cloned().or_else(|| any(x)).and_then(|r| new.get(&r)).cloned()
            };
            *expr = readdress(expr, from, to, &at);
        }
    }
}

/// A component that got another name takes everything in it along. Returns the names of all operators.
fn rename_contents(g: &mut Graph) -> BTreeMap<String, String> {
    let mut new: BTreeMap<String, String> = BTreeMap::new();
    let mut order: Vec<usize> = (0..g.nodes.len()).collect();
    order.sort_by_key(|i| g.nodes[*i].id.matches("/@").count());
    for i in order {
        let n = &mut g.nodes[i];
        if let Some(home) = container(&n.id).and_then(|c| new.get(c)) {
            n.name = format!("{home}/{}", leaf(&n.name));
        }
        new.insert(n.id.clone(), n.name.clone());
    }
    new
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
