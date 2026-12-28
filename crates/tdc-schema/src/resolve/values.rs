//! What the catalog, the adapters and a running TouchDesigner say about one value of a parameter and about the wires of one operator.
//!
//! Every consumer asks here and gets a decision with the fact behind it, never a message: the compiler, documents, plans, the editor and
//! `schema show` each say it in their own words, and some of them stay silent where others mention a doubt. Operators in a reference are
//! decided by `Target::fit`.
use super::Fit;
use crate::schema::{Catalog, Evidence, Fact, Menu, ParKind, Param, Takes, Target};
use serde_json::{Value, json};

/// A word that is given to a parameter, as its menu sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item<'a> {
    /// The parameter has no menu, or takes every text and only suggests some.
    Free,
    Listed,
    /// The list is complete, and the word is not in it.
    Refused(&'a Menu),
    /// The word is not in the list, which may lack some items.
    Unlisted(&'a Menu),
    /// It is a menu, and nobody knows its items.
    NoList,
}

/// The ends of a range. Without one the parameter takes every number in that direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ends {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Ends {
    /// From `[min, max]`, where `null` means that there is no end.
    pub fn of(range: &Value) -> Ends {
        let end = |i: usize| range.get(i).and_then(Value::as_f64);
        Ends { min: end(0), max: end(1) }
    }

    pub fn holds(self, x: f64) -> bool {
        self.min.is_none_or(|m| x >= m) && self.max.is_none_or(|m| x <= m)
    }

    /// Whether every number is inside.
    pub fn open(self) -> bool {
        self == Ends::default()
    }
}

/// A number that is given to a parameter, as its range sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit<'a> {
    Inside,
    /// The declaration does not allow it.
    Refused(&'a Fact<Value>),
    /// TouchDesigner takes it and moves it to the end of the range, as a running one told.
    Moved(&'a Fact<Value>),
    /// The help mentions a range, which nobody measured.
    Mentioned(&'a Fact<Value>),
}

/// Why an operator does not take its wires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wires {
    /// It needs at least this many.
    Few(usize),
    /// It has only this many inputs.
    Many(usize),
}

impl Evidence {
    /// Whether a running TouchDesigner told it, or somebody checked it there. Otherwise it was read.
    pub fn measured(self) -> bool {
        self >= Evidence::Observed
    }

    /// Whether it is certain enough to refuse something. A sentence of the help is not.
    pub fn certain(self) -> bool {
        self >= Evidence::Declared
    }
}

impl Param {
    /// The ends of the range and who names them. `None` where nobody does, or where both are open.
    pub fn ends(&self) -> Option<(Ends, &Fact<Value>)> {
        let f = self.range.as_ref()?;
        Some((Ends::of(&f.value), f)).filter(|(e, _)| !e.open())
    }

    pub fn limit(&self, x: f64) -> Limit<'_> {
        match self.ends().filter(|(e, _)| !e.holds(x)) {
            None => Limit::Inside,
            Some((_, f)) if f.evidence == Evidence::Observed => Limit::Moved(f),
            Some((_, f)) if f.evidence.certain() => Limit::Refused(f),
            Some((_, f)) => Limit::Mentioned(f),
        }
    }
}

impl Catalog {
    /// Whether a reference takes several operators, as far as its type tells it. TouchDesigner has a type of its own for that, whose name ends with `Multi`. Beside
    /// such a type the plain one holds one operator. All other types say nothing about it.
    pub fn several(&self, p: &Param) -> Fit {
        if p.ty.ends_with("Multi") {
            Fit::Yes
        } else if self.types.contains_key(&format!("{}Multi", p.ty)) {
            Fit::No
        } else {
            Fit::Open
        }
    }

    pub fn item<'a>(&self, p: &'a Param, word: &str) -> Item<'a> {
        if self.kind(p) != ParKind::Menu {
            return Item::Free;
        }
        // A number as the interface writes it, so that "07" is none.
        let number = word.parse::<u32>().ok().filter(|n| n.to_string() == word);
        match &p.menu {
            None => Item::NoList,
            Some(m) if m.values.iter().any(|v| v == word) => Item::Listed,
            // TouchDesigner keeps a higher number as well. That shows how it stores one, and not that there is such an item.
            Some(m) if m.numbers.is_some() && number.is_some() => {
                if number <= m.numbers {
                    Item::Listed
                } else {
                    Item::Unlisted(m)
                }
            }
            Some(m) if m.closed => Item::Refused(m),
            Some(m) => Item::Unlisted(m),
        }
    }
}

/// A switch as TouchDesigner stores it: a truth value or a number.
pub fn switch(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| v.as_f64().map(|x| x != 0.0))
}

impl ParKind {
    /// Whether a stored constant is of this kind. `None` where the kind is not known. Of a pulse only the resting state can be stored.
    pub fn stores(&self, v: &Value) -> Option<bool> {
        let number = v.as_f64();
        Some(match self {
            ParKind::Float => v.is_number(),
            ParKind::Int => number.is_some_and(|x| x.fract() == 0.0),
            ParKind::Bool => v.is_boolean() || number.is_some_and(|x| x == 0.0 || x == 1.0),
            ParKind::Pulse => *v == json!(false) || number == Some(0.0),
            ParKind::Str | ParKind::Menu | ParKind::OpenMenu | ParKind::Ref(_) => v.is_string(),
            ParKind::Unknown => return None,
        })
    }
}

impl Takes<'_> {
    /// Whether an operator takes its wires: `filled` of them, in this many `slots` from the first input on.
    pub fn wires(&self, filled: usize, slots: usize) -> Option<Wires> {
        if slots > self.most {
            return Some(Wires::Many(self.most));
        }
        (filled < self.least).then_some(Wires::Few(self.least))
    }

    /// Whether an empty input is sure to keep its number. What another build or platform told does not prove it.
    pub fn is_fixed(&self) -> bool {
        self.certain && !self.is_open()
    }

    /// Whether the operator takes any number of wires. TouchDesigner says 9999 then.
    pub fn is_open(&self) -> bool {
        self.most >= 9999
    }
}

impl Target {
    /// Whether a new operator of this class can be made. `None` where nobody tried.
    pub fn creates(&self, class: &str) -> Option<bool> {
        self.catalog.classes.get(class)?.observed.as_ref().map(|o| !o.refused)
    }

    /// What to say where a program wants one that nobody can make.
    pub fn refused(&self, class: &str) -> Option<(String, &'static str)> {
        let m = || format!("TouchDesigner {} has {class}, but refuses to make a new one", self.catalog.target());
        let fix = "use another operator. One that stands in the network already can stay: read it with `external`, or take it over with `--adopt`";
        (self.creates(class) == Some(false)).then(|| (m(), fix))
    }

    /// Family that an input takes, if that is known.
    pub fn input_family(&self, class: &str, slot: usize) -> Option<&str> {
        self.inlet(class, slot).or_else(|| self.adapters.classes.get(class)?.input_family.as_deref())
    }

    /// Whether an input takes a wire of this family. What a component gives stands in its network, so its own family says nothing.
    pub fn carries_wire(&self, class: &str, slot: usize, family: Option<&str>) -> Fit {
        match (self.input_family(class, slot), family) {
            (None, _) => Fit::Yes,
            (_, None | Some("OP" | "COMP")) => Fit::Open,
            (Some(want), Some(got)) if want == got => Fit::Yes,
            _ => Fit::No,
        }
    }
}
