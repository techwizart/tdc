//! How well a property is known. The audit counts these states and `schema inspect` shows them, so both say the same.
use super::Resolution;
use crate::learned::{Contradiction, Reviewed, WHOLE, disputes};
use crate::schema::{Cause, Class, Evidence, Outcome, ParKind, Param, Property, Target};
use serde::Serialize;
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

/// How well one group of operators is known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub operators: usize,
    pub parameters: usize,
    /// Parameters that a running TouchDesigner has and the catalog leaves out: hidden ones, and those that only one of two operators had.
    pub left_out: usize,
    pub types: Tally,
    pub menus: Tally,
    pub defaults: Tally,
    pub ranges: Tally,
    pub inputs: Tally,
    pub outputs: Tally,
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
        // Whether a parameter exists, and what kind of thing it is, is one question to its declaration.
        let whole = of == Property::Type && (disputes(p, Property::Presence) || disputes(p, Property::Sequence));
        if disputes(p, of) || whole {
            return State::Conflicting;
        }
        let dynamic = p.dynamic.iter().any(|d| d == of.word() || d == WHOLE);
        let sure = |e: Option<Evidence>| match e {
            Some(e) if e.certain() => State::Known,
            // The help cannot know that it differs from one operator to the next.
            _ if dynamic => State::Dynamic,
            _ if p.filtered.iter().any(|d| d == of.word()) => State::Filtered,
            Some(_) => State::Inferred,
            None => State::Missing,
        };
        match of {
            Property::Type => {
                let open = |c: &Cause| *c == Cause::Style;
                let styles = p.conflicts.iter().any(|c| open(&c.cause))
                    && self
                        .findings_of(class, name, p)
                        .iter()
                        .any(|f| f.cause.as_ref().is_some_and(open) && f.resolution == Resolution::Unresolved);
                match kind {
                    _ if styles => State::Conflicting,
                    ParKind::Unknown if self.catalog.likely(p).is_some() => State::Inferred,
                    ParKind::Unknown => State::Missing,
                    _ => State::Known,
                }
            }
            Property::Menu => {
                let cause = |c: Cause| p.conflicts.iter().any(|x| x.cause == c);
                // What a running TouchDesigner listed settles what the help left open.
                let unclear = !p.menu_is_observed() && (cause(Cause::Items) || cause(Cause::Other));
                match &p.menu {
                    Some(_) if unclear => State::Conflicting,
                    Some(_) if cause(Cause::Told(of, Outcome::Incomplete)) => State::Incomplete,
                    m => sure(m.as_ref().map(|m| m.evidence)),
                }
            }
            Property::Default => sure(p.default.as_ref().map(|d| d.evidence)),
            Property::Range => sure(p.range.as_ref().map(|r| r.evidence)),
            Property::Group | Property::Sequence | Property::Presence => State::Known,
        }
    }

    /// The states of one parameter.
    pub fn states(&self, class: &str, name: &str, p: &Param) -> BTreeMap<Property, State> {
        Property::COVERED.into_iter().map(|of| (of, self.state(class, name, p, of))).collect()
    }

    /// How well the numbers of inputs and outputs of a class are known. `against` are the reviewed facts that a TouchDesigner contradicts.
    fn wires(&self, class: &str, against: &[Contradiction]) -> [State; 2] {
        // What stands in a component decides about its connectors.
        let none = if self.catalog.is_a(class, "COMP") { State::NotApplicable } else { State::Missing };
        let own = self.adapters.classes.contains_key(class);
        let wrong = |what| against.iter().any(|c| c.class == class && c.what == what);
        let inputs = match self.takes(class) {
            _ if wrong(Reviewed::Inputs) => State::Conflicting,
            Some(t) if t.elsewhere.is_none() => State::Known,
            Some(_) => State::Inferred,
            None if own => State::Known,
            None => none,
        };
        let outputs = if wrong(Reviewed::Outputs) {
            State::Conflicting
        } else if own || self.outputs(class).is_some() {
            State::Known
        } else if self.gives(class).is_some() {
            // The first one is sure.
            State::Incomplete
        } else {
            none
        };
        [inputs, outputs]
    }

    /// The states of everything in the classes that `of` names.
    pub(crate) fn known_about(&self, against: &[Contradiction], of: &dyn Fn(&Class) -> bool) -> Facts {
        let classes: Vec<(&String, &Class)> = self.catalog.classes.iter().filter(|x| of(x.1)).collect();
        let params = || classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (*n, p, x)));
        let states = |of: Property| State::tally(params().map(|(n, p, x)| self.state(n, p, x, of)));
        let wires: Vec<[State; 2]> = classes.iter().map(|(n, _)| self.wires(n, against)).collect();
        Facts {
            operators: classes.len(),
            parameters: params().count(),
            left_out: classes.iter().filter_map(|x| x.1.observed.as_ref()).map(|o| o.left_out).sum(),
            types: states(Property::Type),
            menus: states(Property::Menu),
            defaults: states(Property::Default),
            ranges: states(Property::Range),
            inputs: State::tally(wires.iter().map(|w| w[0])),
            outputs: State::tally(wires.iter().map(|w| w[1])),
        }
    }
}
