//! A place where the sources of a catalog disagree. What it means is a `Cause`, and every decision asks that. The words are for people.
use super::{NEIGHBOURS, QUOTES, REPEATED};
use serde::{Deserialize, Serialize};

/// Something that a catalog says about a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    Type,
    Menu,
    Default,
    Range,
    Group,
    Sequence,
    Presence,
}

/// What became of a difference between a running TouchDesigner and the catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Only the help stood against the answer, so the answer is used.
    Settled,
    /// The answer is used, and another operator may have more.
    Incomplete,
    /// Something surer stands against the answer and stays.
    Contradicted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The help names another style than the declaration.
    Style,
    /// The help lists the items in an unusual way, and all of them were read.
    Listing,
    /// The help contradicts itself about the items.
    Items,
    /// A running TouchDesigner says something else.
    Told(Property, Outcome),
    /// From a catalog file with words that this version does not write.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Discrepancy {
    pub cause: Cause,
    pub text: String,
}

const STYLE: &str = "declared style ";

impl Property {
    /// Its name in messages, and in the lists of what varies between operators.
    pub fn word(self) -> &'static str {
        match self {
            Property::Type => "type",
            Property::Menu => "menu",
            Property::Default => "default",
            Property::Range => "range",
            Property::Group => "group",
            Property::Sequence => "sequence",
            Property::Presence => "presence",
        }
    }
}

impl Discrepancy {
    pub fn new(cause: Cause, text: impl Into<String>) -> Discrepancy {
        Discrepancy { cause, text: text.into() }
    }

    pub(super) fn style(declared: &str, help: &str) -> Discrepancy {
        Discrepancy::new(Cause::Style, format!("{STYLE}{declared}, parameter help says {help}"))
    }
}

impl From<Discrepancy> for String {
    fn from(d: Discrepancy) -> String {
        d.text
    }
}

/// A catalog file holds only the words, as the import of this crate wrote them, and this is the one place that reads a cause from them. What a
/// running TouchDesigner said stands in no catalog file; it is compared anew each time.
impl From<String> for Discrepancy {
    fn from(text: String) -> Discrepancy {
        let cause = match text.as_str() {
            NEIGHBOURS | REPEATED => Cause::Listing,
            t if t.starts_with(STYLE) => Cause::Style,
            t if t.starts_with(QUOTES) => Cause::Items,
            _ => Cause::Other,
        };
        Discrepancy { cause, text }
    }
}
