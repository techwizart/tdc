//! Operators that a person deleted: which of them come back, and what the deletion took from those that read them.
use super::fields::{Merge, Values};
use super::overrides::INPUTS;
use super::sides::Sides;
use super::{Choice, Decisions};
use crate::plan::default_value;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tdc_backend::snapshot::Snapshot;
use tdc_ir::graph::{ENTER, EXTERNAL, Fields, Graph, LEAVE, LogicalDriver, Node, container};
use tdc_schema::canon::canonical;

/// What a person deleted and the program still has.
#[derive(Default)]
pub(super) struct Deleted {
    /// All of it, now or before the last confirmation.
    gone: BTreeSet<String>,
    /// The part that somebody wants back.
    back: BTreeSet<String>,
}

/// An operator and the components around it, from the inside out.
fn around(id: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(id), |id| container(id))
}

impl Deleted {
    pub(super) fn find(s: &Sides, decisions: &Decisions) -> Deleted {
        let known = |id: &str| s.base.overrides.tombstones.contains(id) || s.base.objects.contains_key(id) && !s.owned.contains_key(id);
        let mut d = Deleted { gone: s.author.nodes.iter().map(|n| n.id.clone()).filter(|id| known(id)).collect(), ..Default::default() };
        d.back = d.gone.iter().filter(|id| d.decided(id, decisions) == Some(Choice::Source)).cloned().collect();
        d
    }

    /// The outermost deleted component around an operator, or the operator itself.
    fn top<'i>(&self, id: &'i str) -> &'i str {
        around(id).filter(|i| self.gone.contains(*i)).last().unwrap_or(id)
    }

    /// What counts for a deleted operator. A decision about a component holds for everything in it that has none of its own, and nothing comes back
    /// without the components around it.
    fn decided(&self, id: &str, decisions: &Decisions) -> Option<Choice> {
        let own = |id: &str| around(id).find_map(|i| decisions.get(i).copied());
        let mut deleted: Vec<&str> = around(id).skip(1).filter(|i| self.gone.contains(*i)).collect();
        deleted.reverse();
        deleted.into_iter().map(own).find(|c| *c != Some(Choice::Source)).unwrap_or_else(|| own(id))
    }

    fn stays(&self, id: &str) -> bool {
        self.gone.contains(id) && !self.back.contains(id)
    }
}

/// What a parameter names, where that is a list of operators or nothing.
fn named(d: &LogicalDriver) -> Option<Vec<&str>> {
    match d {
        LogicalDriver::Reference { target } => Some(vec![target]),
        LogicalDriver::References { targets } => Some(targets.iter().map(String::as_str).collect()),
        LogicalDriver::Default => Some(vec![]),
        LogicalDriver::Constant { value } if value == "" => Some(vec![]),
        _ => None,
    }
}

/// TouchDesigner keeps the text of a parameter whose operator is gone, so it names nothing now.
fn dead(id: &str, live: &Snapshot) -> bool {
    id.strip_prefix(EXTERNAL).is_some_and(|n| live.object(n).is_none())
}

impl Merge<'_> {
    /// Whether one of these operators gives the wire. A wire at a component also needs the operator behind the connector.
    fn carries(&self, g: &Graph, id: &str, slot: usize, wire: &Value, of: &dyn Fn(&str) -> bool) -> bool {
        let Some(src) = wire["src"].as_str() else { return false };
        let borders = |at: &str, side: &'static str, k: u64| {
            // Only a component has such connectors, so nothing else needs the search.
            at.ends_with("/@") && g.borders(self.sides.t).get(&(at, side, k as u32)).is_some_and(|i| of(&g.nodes[*i].id))
        };
        of(src) || borders(src, LEAVE, wire["out"].as_u64().unwrap_or(0)) || borders(id, ENTER, slot as u64)
    }

    /// Whether a value of the program needs one of these operators.
    fn needs(&self, g: &Graph, id: &str, key: &str, v: &Value, of: &dyn Fn(&str) -> bool) -> bool {
        if key == INPUTS {
            return v.as_array().into_iter().flatten().enumerate().any(|(i, w)| self.carries(g, id, i, w, of));
        }
        if let Some(i) = key.strip_prefix("in.") {
            return self.carries(g, id, i.parse().unwrap_or(0), v, of);
        }
        match LogicalDriver::read(v) {
            Some(LogicalDriver::Export { source, .. }) => {
                of(&source) || g.node(&source).is_some_and(|n| n.params.values().flat_map(|d| d.sources()).any(of))
            }
            Some(LogicalDriver::Bind { target, .. }) => of(&target),
            Some(d) => named(&d).is_some_and(|all| all.into_iter().any(of)),
            None => false,
        }
    }

    /// Whether `seen` is what a deletion leaves of `full`, or `full` itself. Anything else is an edit of its own.
    fn only_lost(&self, id: &str, key: &str, full: &Value, seen: &Value) -> bool {
        let (g, live) = (&self.sides.base.author, self.sides.live);
        let gone = |id: &str| self.deleted.gone.contains(id);
        if canonical(full) == canonical(seen) {
            return true;
        }
        if !self.needs(g, id, key, full, &gone) {
            return false;
        }
        if key == INPUTS {
            let (closed, open) = (
                without(full, &|i, w| self.carries(g, id, i, w, &gone), true),
                without(full, &|i, w| self.carries(g, id, i, w, &gone), false),
            );
            return [closed, open].iter().any(|v| canonical(v) == canonical(seen));
        }
        if key.starts_with("in.") {
            return seen.is_null();
        }
        match (LogicalDriver::read(full), LogicalDriver::read(seen)) {
            (Some(LogicalDriver::Export { .. }), Some(LogicalDriver::Constant { .. } | LogicalDriver::Default)) => true,
            (Some(LogicalDriver::Bind { param, .. }), Some(LogicalDriver::Bind { target, param: p })) => param == p && dead(&target, live),
            (Some(full), Some(seen)) => match (named(&full), named(&seen)) {
                (Some(full), Some(seen)) => {
                    full.into_iter().filter(|x| !gone(x)).eq(seen.into_iter().filter(|x| !gone(x) && !dead(x, live)))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// A value of the program without the operators that stay deleted. `rest` stands where nothing of it is left.
    fn what_is_there(&self, id: &str, key: &str, v: &Value, rest: &Value) -> Value {
        let g = self.sides.author;
        let stays = |id: &str| self.deleted.stays(id);
        if !self.needs(g, id, key, v, &stays) {
            return v.clone();
        }
        if key == INPUTS {
            // Only where any number of wires fits, the others move up. Elsewhere that could give a wire to another input.
            let close = g.node(id).and_then(|n| self.sides.t.takes(&n.class)).is_some_and(|k| k.is_open());
            return without(v, &|i, w| self.carries(g, id, i, w, &stays), close);
        }
        if key.starts_with("in.") {
            return Value::Null;
        }
        match LogicalDriver::read(v) {
            Some(LogicalDriver::References { mut targets }) => {
                targets.retain(|x| !stays(x));
                match targets.len() {
                    0 => rest.clone(),
                    // A list has at least two.
                    1 => LogicalDriver::Reference { target: targets.remove(0) }.json(),
                    _ => LogicalDriver::References { targets }.json(),
                }
            }
            _ => rest.clone(),
        }
    }

    /// The value of a field that lost an operator which comes back now: the one of the program, as far as its operators are there. `None` if
    /// nothing of it comes back, or if somebody changed the field otherwise.
    pub(super) fn returned(&self, id: &str, key: &str, old: Option<&Value>, live: Option<&Value>, author: &Value) -> Option<Value> {
        let back = |id: &str| self.deleted.back.contains(id);
        if self.deleted.back.is_empty() || !self.needs(self.sides.author, id, key, author, &back) {
            return None;
        }
        self.only_lost(id, key, old?, live?).then(|| self.what_is_there(id, key, author, live.unwrap_or(&Value::Null)))
    }

    /// The program still has an operator that a person deleted, alone or with a component around it.
    pub(super) fn deleted_by_hand(&mut self, n: &Node, want: &Fields) {
        let (s, id) = (self.sides, n.id.as_str());
        let was = s.old.get(id);
        match self.deleted.decided(id, self.decisions) {
            Some(Choice::Source) => self.made_again(n, want),
            Some(Choice::Live) => drop(self.overrides.tombstones.insert(id.into())),
            _ if was == Some(want) => drop(self.overrides.tombstones.insert(id.into())),
            _ => {
                // What is new in a deleted component, or changed there, is a question about that component.
                let top = self.deleted.top(id);
                if !self.conflicts.iter().any(|c| c.id == top && c.reason == "delete_edit") {
                    let v = Values { base: json!(was), source: json!(want), live: Value::Null };
                    self.conflict("E510", "delete_edit", top, None, v, &[Choice::Source, Choice::Live]);
                }
            }
        }
    }

    /// What has to come back so that these operators have everything that the program gives them.
    pub(super) fn deleted_for(&self, g: &Graph, ids: &[String]) -> BTreeSet<String> {
        let nodes = ids.iter().filter_map(|id| g.node(id));
        let sources =
            nodes.flat_map(|n| n.inputs.iter().flatten().map(|w| w.src.as_str()).chain(n.params.values().flat_map(|d| d.sources())));
        sources.filter(|id| self.overrides.tombstones.contains(*id)).map(|id| self.deleted.top(id).to_string()).collect()
    }

    /// Whether a component around an operator is deleted, so that the operator has no place.
    pub(super) fn homeless(&self, id: &str) -> bool {
        self.deleted.top(id) != id
    }

    /// An operator that comes back does so as the program describes it, without what is still deleted.
    fn made_again(&mut self, n: &Node, want: &Fields) {
        let s = self.sides;
        if self.taken(n) {
            return;
        }
        let fixed = s.t.takes(&n.class).is_some_and(|k| k.is_fixed());
        let list = json!(n.inputs);
        let mut fields: Vec<(&str, &Value)> =
            want.iter().filter(|x| fixed || !x.0.starts_with("in.")).map(|(k, v)| (k.as_str(), v)).collect();
        if !fixed {
            fields.push((INPUTS, &list));
        }
        for (key, v) in fields {
            let there = self.what_is_there(&n.id, key, v, &default_value());
            if there != *v {
                self.overrides.set(&n.id, key, there, false);
            }
        }
    }

    /// Says what is still deleted, as long as it is, and what else did not come back.
    pub(super) fn note_deleted(&mut self) {
        let still = &self.overrides.tombstones;
        let apart = |id: &&String| container(id).is_none_or(|c| !still.contains(c));
        let mut notes = vec![];
        for id in still.iter().filter(apart).filter(|id| !self.copied.contains(*id)) {
            let with = if id.ends_with("/@") { " with everything in it" } else { "" };
            notes.push(format!(
                "{id} was deleted by hand{with}; a tombstone keeps it deleted. `tdl sync resolve {id} source` makes it again with the next send"
            ));
        }
        for id in self.decisions.iter().filter(|d| *d.1 == Choice::Source && still.contains(d.0)).map(|d| d.0) {
            let top = self.deleted.top(id);
            if top != id {
                notes.push(format!(
                    "{id} has no place without {top}, which is deleted as well: `tdl sync resolve {top} source` brings back both"
                ));
            }
        }
        let back = |id: &str| self.deleted.back.contains(id);
        for n in self.program.nodes.iter().filter(|n| !self.deleted.back.is_empty() && !back(&n.id)) {
            for (key, o) in self.overrides.fields.get(&n.id).into_iter().flatten() {
                let list = json!(n.inputs);
                let want = self.program.fields(n);
                let Some(v) = (if key == INPUTS { Some(&list) } else { want.get(key) }) else { continue };
                let g = &self.program;
                if self.needs(g, &n.id, key, v, &back) && !self.needs(g, &n.id, key, &o.value, &back) {
                    let short = key.strip_prefix("par.").unwrap_or(key);
                    notes.push(format!(
                        "{}#{key} was changed by hand too and stays so, without what comes back; `tdl sync release {} {short}` gives it back to the program after the send",
                        n.id, n.id
                    ));
                }
            }
        }
        self.notes.extend(notes);
    }
}

/// A list of wires without those that `lost` names, moved together or with the places left empty.
fn without(list: &Value, lost: &dyn Fn(usize, &Value) -> bool, close: bool) -> Value {
    let all = list.as_array().into_iter().flatten().enumerate();
    let mut v: Vec<Value> = all
        .map(|(i, w)| if lost(i, w) { None } else { Some(w.clone()) })
        .filter(|w| !close || w.is_some())
        .map(Option::unwrap_or_default)
        .collect();
    while v.last().is_some_and(Value::is_null) {
        v.pop();
    }
    Value::Array(v)
}
