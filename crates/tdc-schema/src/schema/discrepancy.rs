//! A place where the sources of a catalog disagree. What it means is a `Cause`, and every decision asks that. The words are for people.
use super::{NEIGHBOURS, QUOTES, REPEATED};
use serde::{Deserialize, Serialize};

/// Something that a catalog says about a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
#[serde(from = "Stored", into = "Stored")]
pub struct Discrepancy {
    pub cause: Cause,
    pub text: String,
}

const STYLE: &str = "declared style ";

impl Cause {
    /// The property in question. Whether a parameter exists, and what kind of thing it is, is one question to its declaration.
    pub fn about(self) -> Property {
        match self {
            Cause::Style | Cause::Told(Property::Presence | Property::Sequence, _) => Property::Type,
            Cause::Listing | Cause::Items | Cause::Other => Property::Menu,
            Cause::Told(of, _) => of,
        }
    }
}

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

/// How a catalog file holds a discrepancy: what the help disagrees about is a text, as the import wrote it. What a running TouchDesigner said has its
/// cause beside the text.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Words(String),
    Told { about: Property, outcome: Outcome, text: String },
}

impl From<Discrepancy> for Stored {
    fn from(d: Discrepancy) -> Stored {
        match d.cause {
            Cause::Told(about, outcome) => Stored::Told { about, outcome, text: d.text },
            _ => Stored::Words(d.text),
        }
    }
}

impl From<Stored> for Discrepancy {
    fn from(s: Stored) -> Discrepancy {
        match s {
            Stored::Told { about, outcome, text } => Discrepancy::new(Cause::Told(about, outcome), text),
            Stored::Words(text) => text.into(),
        }
    }
}

/// This is the one place that reads a cause from words, and only from those of the import.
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
