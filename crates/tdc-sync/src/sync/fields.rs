//! Decisions about single fields: the kernel decides, and what it cannot decide becomes a conflict.
use super::restore::Deleted;
use super::sides::Sides;
use super::{Choice, Conflict, Decisions, Overrides, address};
use crate::plan::{default_value, observed};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::opaque_bind;
use tdc_ir::graph::{Graph, LogicalDriver, Place};
use tdc_ir::kernel::merge::{FieldFacts, Resolution, resolve_field};
use tdc_ir::kernel::share::ambiguous_edit;
use tdc_schema::canon::{Interner, canonical};

pub(super) struct Merge<'a> {
    pub(super) sides: &'a Sides<'a>,
    pub(super) decisions: &'a Decisions,
    pool: Interner,
    /// The author graph, and values that this merge has to restore.
    pub(super) program: Graph,
    pub(super) conflicts: Vec<Conflict>,
    pub(super) overrides: Overrides,
    pub(super) deletes: BTreeSet<String>,
    pub(super) notes: Vec<String>,
    /// Confirmed overrides, at the places that the fields have in the new graph.
    pub(super) previous: Overrides,
    /// Fields of the new graph that another operator held when the network was confirmed.
    pub(super) arrived: BTreeMap<Place, Origins>,
    /// Fields that left their operator. The old operator takes the value of the program.
    pub(super) vacated: BTreeSet<Place>,
    pub(super) deleted: Deleted,
    /// Deleted operators of which a copy stands somewhere else, which a note says already.
    pub(super) copied: BTreeSet<String>,
}

/// Where the value of a field comes from.
#[derive(Clone, Default)]
pub(super) struct Origins {
    /// Value of the program that was confirmed.
    pub(super) old: Option<Value>,
    /// Confirmed value.
    pub(super) base: Option<Value>,
    /// Observation.
    pub(super) live: Option<Value>,
}

/// One parameter or input of a shared operator.
pub(super) struct Row {
    pub(super) key: String,
    /// Confirmed value.
    pub(super) base: Option<Value>,
    /// Value of the new program.
    pub(super) author: Option<Value>,
    /// Observation.
    pub(super) live: Option<Value>,
}

/// What a conflict shows of the base, the program and the network.
pub(super) struct Values {
    pub(super) base: Value,
    pub(super) source: Value,
    pub(super) live: Value,
}

impl<'a> Merge<'a> {
    pub(super) fn new(sides: &'a Sides<'a>, decisions: &'a Decisions) -> Merge<'a> {
        Merge {
            sides,
            decisions,
            pool: Interner::default(),
            program: sides.author.clone(),
            conflicts: vec![],
            overrides: Overrides::default(),
            deletes: BTreeSet::new(),
            notes: vec![],
            previous: sides.base.overrides.clone(),
            arrived: BTreeMap::new(),
            vacated: BTreeSet::new(),
            deleted: Deleted::find(sides, decisions),
            copied: BTreeSet::new(),
        }
    }

    /// Records a conflict between the values of base, program and network.
    pub(super) fn conflict(
        &mut self,
        code: &str,
        reason: &str,
        id: &str,
        field: Option<&str>,
        v: Values,
        choices: &[Choice],
    ) -> &mut Conflict {
        let Values { base, source, live } = v;
        self.conflicts.push(Conflict {
            code: code.into(),
            reason: reason.into(),
            id: id.into(),
            field: field.map(Into::into),
            base,
            source,
            live,
            choices: choices.to_vec(),
            shares: vec![],
        });
        self.conflicts.last_mut().expect("just pushed")
    }

    /// Follows fields whose operator was combined with another one, or is not any more.
    pub(super) fn relocate(&mut self) {
        let s = self.sides;
        let Some(was) = &s.base.author.optimized else { return };
        for (id, fields) in &was.fused {
            let have = s.owned.get(id.as_str()).map(|o| (*o, s.live.fields(o, &s.ids, s.t)));
            for (key, place) in fields {
                let from = (id.clone(), key.clone());
                // Without a new place the field is judged where it is.
                let Some(to) = s.author.physical(place).filter(|to| *to != from) else { continue };
                self.vacated.insert(from);
                let old = s.old.get(id).and_then(|f| f.get(key)).cloned();
                let base = s.base.confirmed.get(id).and_then(|f| f.get(key)).cloned();
                let live = have.as_ref().and_then(|(o, f)| observed(o, f, key));
                if let Some(o) = s.base.overrides.get(id, key).cloned() {
                    self.previous.release(id, key);
                    self.previous.set(&to.0, &to.1, o.value, o.pin);
                    self.notes.push(format!("the manual value of {id}#{key} moves to {}#{}", to.0, to.1));
                }
                self.arrived.insert(to, Origins { old, base, live });
            }
        }
    }

    /// An edit of an operator that computes several values has no single meaning. Returns the fields that
    /// were edited, with the value to restore where the person chose the program.
    pub(super) fn shared(&mut self, id: &str, with: &[String], rows: &[Row]) -> Vec<(String, Option<Value>)> {
        let mut back = vec![];
        for Row { key, base, author, live } in rows {
            let [b, l] = [base, live].map(|v| self.pool.optional(v.as_ref()));
            let a = author.as_ref().map_or(b, |v| self.pool.value(v));
            if !ambiguous_edit(b, a, l) {
                continue;
            }
            if self.decisions.get(&address(id, Some(key))) == Some(&Choice::Source) {
                let v = author.clone().or_else(|| base.clone()).unwrap_or_else(default_value);
                back.push((key.clone(), Some(v)));
                continue;
            }
            let or_null = |v: &Option<Value>| v.clone().unwrap_or_default();
            let v = Values { base: or_null(base), source: or_null(author), live: or_null(live) };
            self.conflict("E521", "shared", id, Some(key), v, &[Choice::Source, Choice::Live]).shares = with.to_vec();
            back.push((key.clone(), None));
        }
        back
    }

    /// Resolves one atomic field and records the remaining manual delta.
    pub(super) fn field(&mut self, id: &str, key: &str, from: Origins, author: &Value) {
        let previous = self.previous.get(id, key).cloned();
        let previous = previous.as_ref();
        let from = self.arrived.get(&(id.to_string(), key.to_string())).cloned().unwrap_or(from);
        let (old, base, live) = (from.old.as_ref(), from.base.as_ref(), from.live.as_ref());
        let pinned = previous.is_some_and(|o| o.pin);
        // What only a deletion took is no edit of its own, so it returns together with the operator.
        if let Some(v) = self.returned(id, key, old, live, author).filter(|_| !pinned) {
            if v != *author {
                self.overrides.set(id, key, v, false);
            }
            return;
        }
        // An unobserved field gives no evidence of an edit, so it counts as unchanged.
        let null = Value::Null;
        let live = live.or(base);
        let f = FieldFacts {
            // A field that the author did not control before has the confirmed observation as its origin.
            author_base: self.pool.optional(old.or(base)),
            base: self.pool.optional(base),
            author: self.pool.value(author),
            live: self.pool.optional(live),
            has_override: previous.is_some(),
            pinned,
            // An opaque bind is only not understood. Its text is known, so it can be written again.
            writable: key != "class" && ![base, live].into_iter().flatten().any(unreadable),
        };
        let l = live.unwrap_or(&null).clone();
        let mut keep = |value: Value, pin: bool| {
            if pin || self.pool.value(&value) != f.author {
                self.overrides.set(id, key, value, pin);
            }
        };
        // A confirmed override is what the base holds. Another one was promised by a request that stopped before it wrote it, so it is still to come.
        let waits = previous.filter(|o| f.writable && f.live == f.base && canonical(&o.value) != canonical(base.unwrap_or(&null)));
        if let Some(o) = waits.filter(|_| pinned || f.author == f.author_base) {
            keep(o.value.clone(), pinned);
            return;
        }
        let (reason, choices): (&str, &[Choice]) = match resolve_field(&f) {
            Resolution::Value(v) => {
                if v != f.author {
                    keep(l, pinned);
                } else if pinned {
                    keep(author.clone(), true);
                }
                return;
            }
            Resolution::Divergent => ("divergent", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::SourceMasked => ("source_masked", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::PinEdited => ("pin_edited", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::Protected => ("protected", &[]),
        };
        match self.decisions.get(&address(id, Some(key))) {
            Some(c) if choices.contains(c) => match c {
                Choice::Source => {}
                Choice::Live => keep(l, false),
                Choice::Pin => keep(l, true),
            },
            _ => {
                let v = Values { base: base.unwrap_or(&null).clone(), source: author.clone(), live: l };
                self.conflict("E510", reason, id, Some(key), v, choices);
            }
        }
    }
}

/// Whether a value is in a form of the host that nobody here can write again.
fn unreadable(v: &Value) -> bool {
    LogicalDriver::read(v).is_some_and(|l| matches!(l, LogicalDriver::Opaque { .. }) && opaque_bind(&l).is_none())
}
