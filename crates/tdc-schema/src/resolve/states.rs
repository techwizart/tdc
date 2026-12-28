//! How well a property is known. The audit counts these states and `schema inspect` shows them, so both say the same.
use super::Resolution;
use crate::learned::WHOLE;
use crate::schema::{Cause, Class, Evidence, ParKind, Param, Property, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Declared, reviewed, or told by a running TouchDesigner of this build.
    Known,
    /// Only the help says so, or a TouchDesigner of another build.
    Inferred,
    /// What is known is right, and there may be more.
    Incomplete,
    /// A running TouchDesigner has it, but it differs from one operator to the next. It is no fact about the class.
    Dynamic,
    /// A running TouchDesigner told it, and it was left out, because it may name something on one computer. Whether it is a fact is open.
    Filtered,
    /// Sources contradict each other, and nobody decided.
    Conflicting,
    /// Nobody knows it.
    Missing,
    /// There is no such thing, such as the default of a pulse.
    NotApplicable,
}

/// Numbers of something by state. Every state is there, also with 0.
pub type Tally = BTreeMap<State, usize>;

impl State {
    pub const ALL: [State; 8] = {
        use State::*;
        [Known, Inferred, Incomplete, Dynamic, Filtered, Conflicting, Missing, NotApplicable]
    };

    pub fn tally(all: impl IntoIterator<Item = State>) -> Tally {
        let mut out: Tally = State::ALL.into_iter().map(|s| (s, 0)).collect();
        all.into_iter().for_each(|s| *out.entry(s).or_default() += 1);
        out
    }
}

impl Property {
    /// Those that every parameter is asked for.
    pub const COVERED: [Property; 4] = [Property::Type, Property::Menu, Property::Default, Property::Range];
}

impl Target {
    /// How well a property of a parameter is known. A conflict that is settled leaves no trace here.
    pub fn state(&self, class: &str, name: &str, p: &Param, of: Property) -> State {
        let kind = self.catalog.kind(p);
        let applies = match of {
            Property::Menu => kind == ParKind::Menu,
            Property::Range => matches!(kind, ParKind::Float | ParKind::Int),
            // An event keeps no value.
            Property::Default => kind != ParKind::Pulse,
            _ => true,
        };
        if !applies {
            return State::NotApplicable;
        }
        // What the report of conflicts leaves open is open here too.
        let findings = if p.conflicts.is_empty() { vec![] } else { self.findings_of(class, name, p) };
        let is = |how| findings.iter().any(|f| f.resolution == how && f.cause.is_some_and(|c| c.about() == of));
        if is(Resolution::Unresolved) {
            return State::Conflicting;
        }
        let named = |all: &[String]| all.iter().any(|d| d == of.word() || d == WHOLE);
        let evidence = match of {
            // The rest of the list may still be there.
            Property::Menu if named(&p.filtered) => return State::Filtered,
            Property::Menu if p.menu.is_some() && is(Resolution::Incomplete) => return State::Incomplete,
            Property::Type if kind == ParKind::Unknown => self.catalog.likely(p).map(|_| Evidence::Hint),
            Property::Menu => p.menu.as_ref().map(|m| m.evidence),
            Property::Default => p.default.as_ref().map(|d| d.evidence),
            Property::Range => p.range.as_ref().map(|r| r.evidence),
            _ => Some(Evidence::Declared),
        };
        match evidence {
            Some(e) if e.certain() => State::Known,
            // The help cannot know that it differs from one operator to the next.
            _ if of != Property::Type && named(&p.dynamic) => State::Dynamic,
            _ if named(&p.filtered) => State::Filtered,
            Some(_) => State::Inferred,
            None => State::Missing,
        }
    }

    /// The states of one parameter.
    pub fn states(&self, class: &str, name: &str, p: &Param) -> BTreeMap<Property, State> {
        Property::COVERED.into_iter().map(|of| (of, self.state(class, name, p, of))).collect()
    }

    /// What a new operator has of a parameter, `null` where nobody knows. That a parameter is greyed out follows from the values of others, so no catalog says it.
    pub fn status(&self, class: &str, p: &Param) -> Value {
        let asked = self.catalog.classes.get(class).is_some_and(|k| k.was_asked() && !k.is_custom());
        let absent = p.conflicts.iter().any(|c| matches!(c.cause, Cause::Told(Property::Presence, _)));
        // A heading, or a numbered list that a new operator does not have yet, got no answer.
        let told = asked && !absent && (p.label.is_some() || p.default.as_ref().is_some_and(|d| d.evidence.certain()));
        let fact = |of: &str, x: bool| (told && !p.dynamic.iter().any(|d| d == of || d == WHOLE)).then_some(x);
        json!({
            "present": (told || asked && absent).then_some(!absent), "hidden": fact("hidden", p.hidden), "read_only": fact("read_only", p.read_only), "disabled": null,
        })
    }

    /// How well the numbers of inputs and outputs of a class are known.
    fn wires(&self, class: &str) -> [State; 2] {
        // What stands in a component decides about its connectors.
        let none = if self.catalog.is_a(class, "COMP") { State::NotApplicable } else { State::Missing };
        let inputs = self.takes(class).map_or(none, |k| if k.certain { State::Known } else { State::Inferred });
        let outputs = match self.outputs(class) {
            Some(_) => State::Known,
            // The first one is sure.
            None if self.gives(class) => State::Incomplete,
            None => none,
        };
        [inputs, outputs]
    }

    /// The states of everything in the classes that `of` names, by property.
    pub(crate) fn tallies(&self, of: &dyn Fn(&Class) -> bool) -> BTreeMap<&'static str, Tally> {
        let mut all: BTreeMap<&str, Vec<State>> = BTreeMap::new();
        for (n, k) in self.catalog.classes.iter().filter(|x| of(x.1)) {
            let mut note = |what, state| all.entry(what).or_default().push(state);
            for (what, of) in
                [("types", Property::Type), ("menus", Property::Menu), ("defaults", Property::Default), ("ranges", Property::Range)]
            {
                k.params.iter().for_each(|(p, x)| note(what, self.state(n, p, x, of)));
            }
            let [inputs, outputs] = self.wires(n);
            note("inputs", inputs);
            note("outputs", outputs);
        }
        let names = ["types", "menus", "defaults", "ranges", "inputs", "outputs"];
        names.map(|what| (what, State::tally(all.remove(what).unwrap_or_default()))).into()
    }
}
