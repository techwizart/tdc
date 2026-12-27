//! The file of reviewed corrections, `schemas/contracts.json`: its rows, its checks, and what applies to one catalog.
use super::{Ends, Resolved};
use crate::schema::Catalog;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

pub const FORMAT: &str = "tdl.contracts/1";

/// File in the schema directory.
pub const FILE: &str = "contracts.json";

/// How well a contract is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proof {
    /// The list is complete: everything else is an error.
    Confirmed,
    /// The list is likely: what only the declaration allows is a warning.
    Inferred,
    /// Nothing is known beyond the declaration, which is applied as it is.
    Unresolved,
}

/// A correction for some reference parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    /// `CLASS.NAME`, or `*.NAME` for every class that declares a reference with this name.
    pub params: Vec<String>,
    /// Families and classes. A class stands for everything that inherits from it.
    pub accepts: Vec<String>,
    /// Classes that certainly do not fit, for lists that are not complete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refuses: Vec<String>,
    /// Names that the help still uses for the parameter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub called: Vec<String>,
    pub evidence: Proof,
    pub source: String,
}

/// Styles that the help words in another way. Without `why` they mean the same; with it the declaration holds for that reason.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub declared: String,
    pub help: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Who puts operators into a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contents {
    /// The network in it belongs to whoever builds the project.
    Program,
    /// TouchDesigner builds the network itself and replaces what others put there, or shows something from elsewhere.
    Own,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keeps {
    pub classes: Vec<String>,
    pub contents: Contents,
    /// Families that components of these classes draw, each operator only with its render flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub draws: Vec<String>,
    /// Parameters, as `CLASS.NAME`, that choose which of these components are drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn_by: Vec<String>,
    /// What TouchDesigner itself puts into a new one, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brings: Option<String>,
    pub evidence: Proof,
    pub source: String,
}

/// A switch of an operator that is no parameter, such as whether it is drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flag {
    /// Name in a program.
    pub name: String,
    /// Name in the interface of the host.
    pub attribute: String,
    /// Families and classes that have it.
    pub accepts: Vec<String>,
    /// Families and classes that probably have it: a warning.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub likely: Vec<String>,
    /// The value that an operator has when nobody touched it, where another value changes a result. An import writes such another value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain: Option<bool>,
    /// The families and classes for which `plain` holds. Without a list: all that have the flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_of: Vec<String>,
    /// People move it all the time while they work. The program only says how a new operator starts; later nothing compares or writes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub personal: bool,
    /// It holds a text, such as the comment of an operator, and no `true` or `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
    pub about: String,
    pub source: String,
}

/// Custom parameters that the host itself gives to every operator of a class. No declaration lists them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub class: String,
    pub params: BTreeMap<String, crate::schema::Param>,
    pub source: String,
}

/// References that take several operators, or a pattern of names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Several {
    pub params: Vec<String>,
    pub source: String,
}

/// A parameter counts only while another one has one of these values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    pub param: String,
    pub is: Vec<Value>,
    /// What the other one holds where a program does not set it. Absent: unknown, and then nothing is said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otherwise: Option<Value>,
}

/// What the value of a parameter has to agree with. A small contract, not a language of rules: a range, one other parameter, or the names
/// that an operator has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// `CLASS.NAME`. `*` stands for every class, and at the end of a name for the rest of it.
    pub params: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// The row counts only while the parameter itself has one of these values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value: Vec<Value>,
    /// The value is useless unless one of these parameters is set as well.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The value must not be greater than the one of this parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_above: Option<String>,
    /// The range depends on the computer or license that runs the project, so what lies outside is only mentioned.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runtime: bool,
    /// The value names channels or attributes of the operator in the first of these parameters that is set. `@0` is the first input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names_from: Vec<String>,
    /// All operators that these parameters name have to be equally long. `when` then says in which mode, and the others are not idle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_length: bool,
    pub evidence: Proof,
    pub source: String,
}

impl Setting {
    pub fn ends(&self) -> Ends {
        Ends { min: self.min, max: self.max }
    }

    /// Whether the row limits a number. `when` then says in which mode the limit holds, and says nothing about the other modes.
    pub fn ranged(&self) -> bool {
        self.min.is_some() || self.max.is_some() || self.not_above.is_some()
    }
}

/// Where the names of channels come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameRule {
    /// A text with the names, which may hold ranges such as `chan[1-3]`.
    Param(String),
    /// Name and value of the first block of a numbered list.
    Numbered(String, String),
    /// The same as this input has.
    Input(usize),
    /// Those of all inputs.
    Inputs,
    Fixed(Vec<String>),
}

/// Names of the channels of an operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Names {
    /// Families and classes. The first row that fits counts.
    pub classes: Vec<String>,
    pub rule: NameRule,
    /// Parameters that change the names in a way that is not described here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unless: Vec<String>,
    pub evidence: Proof,
    pub source: String,
}

/// Where the number of samples or pixels comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthRule {
    /// Product of these parameters, for an operator without inputs.
    Params(Vec<String>),
    /// The same as this input has.
    Input(usize),
}

/// How many instances an operator gives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Length {
    /// Families and classes. The first row that fits counts.
    pub classes: Vec<String>,
    pub rule: LengthRule,
    /// Known only while these parameters have these values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub requires: BTreeMap<String, Value>,
    pub source: String,
}

/// Operators that keep an image, which is lost when what comes in at `input` gets another size or format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    pub classes: Vec<String>,
    pub input: usize,
    /// Parameters of the operators before it that decide about size and format.
    pub params: Vec<String>,
    /// An operator that has these values, and other values than those in `follows`, decides alone. What stands before it does not matter.
    pub own: BTreeMap<String, Vec<String>>,
    pub follows: BTreeMap<String, Vec<String>>,
    pub source: String,
}

/// Parameters through which TouchDesigner itself loads a component from a file of its own computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loads {
    pub classes: Vec<String>,
    pub params: Vec<String>,
    pub source: String,
}

/// Parameters by which one sees that an operator may do something to the computer or the project as soon as it exists. An operator that has one
/// is not made only to look at it, unless somebody asks for exactly that.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Risk {
    /// What it may do, in words.
    pub why: String,
    /// Names, with `*` at the beginning for every name with this end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
    /// Types of the catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    /// Operators whose parameters do not show it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    pub source: String,
}

/// Operator that makes a black, transparent image as large as its input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Black {
    pub class: String,
    pub values: BTreeMap<String, Value>,
    pub source: String,
}

/// Operators that keep nothing from one cook to the next, so a change of their parameters loses nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stateless {
    pub classes: Vec<String>,
    pub source: String,
}

/// Families and classes whose operators have at least one output, so that a wire may start at the first one. Only a component has none until
/// the program puts something into it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gives {
    pub classes: Vec<String>,
    /// Classes of that kind that are none of these all the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    pub source: String,
}

/// What operators without an adapter read one frame late, so that a loop through it is no circle within one frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delays {
    pub classes: Vec<String>,
    /// All of their wires.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wires: bool,
    /// These references.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
    pub source: String,
}

/// References that do not read all of the operator that they name. A loop that is none for this reason stays marked as unconfirmed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reads {
    /// `CLASS.NAME`.
    pub params: Vec<String>,
    /// Parameters of the named operator that do not matter to the reader.
    pub without: Vec<String>,
    /// The reader looks at a chain: the named operator and those above it, up to the one that this other parameter of the reader names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_to: Option<String>,
    pub source: String,
}

/// Operators whose content somebody writes, and not another operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub classes: Vec<String>,
    /// The content is rows of cells.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub table: bool,
    /// TouchDesigner itself writes something into a new one, so an empty one has to be asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filled: bool,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbered {
    pub params: Vec<String>,
    pub most: u32,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Public {
    pub source: String,
    pub words: std::collections::BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contracts {
    pub format: String,
    pub builds: Vec<String>,
    pub references: Vec<Correction>,
    pub styles: Vec<Style>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Keeps>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<Flag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<Custom>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub several: Vec<Several>,
    /// Menus whose items follow something else, such as another parameter, a file or a device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grows: Vec<Several>,
    /// Menus whose items have numbers and no names, each with the highest number. That a new operator lists nothing is no proof of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub numbered: Vec<Numbered>,
    /// Words of TouchDesigner that the help forgot, so that they are no secret of a computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public: Option<Public>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<Names>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lengths: Vec<Length>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stateless: Vec<Stateless>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<Memory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<Loads>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black: Option<Black>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Gives>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delays: Vec<Delays>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<Reads>,
    /// Kinds of components that have a connector at the top and one at the bottom. A wire joins two of one kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hierarchy: Vec<Gives>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<Texts>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub creation: Vec<Risk>,
    /// Operators that declare no parameter of their own, although there is nothing to hide.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain: Vec<Stateless>,
}

impl Contracts {
    pub fn parse(text: &str) -> Res<Contracts> {
        let c: Contracts =
            serde_json::from_str(text).map_err(|e| Diagnostic::error("E401", format!("invalid parameter contracts: {e}")))?;
        let bad = |m: String| Err(Diagnostic::error("E401", format!("parameter contracts: {m}")));
        if c.format != FORMAT {
            return bad(format!("unsupported format `{}`", c.format));
        }
        for r in &c.references {
            if r.accepts.is_empty() || r.source.is_empty() || r.evidence == Proof::Unresolved {
                return bad(format!("{:?} needs a list, a source and `confirmed` or `inferred`", r.params));
            }
            if let Some(p) = r.params.iter().find(|p| p.split('.').filter(|x| !x.is_empty()).count() != 2) {
                return bad(format!("{p:?} is not CLASS.NAME or *.NAME"));
            }
        }
        if let Some(k) = c.components.iter().find(|k| k.classes.is_empty() || k.source.is_empty() || k.evidence == Proof::Unresolved) {
            return bad(format!("{:?} needs classes, a source and `confirmed` or `inferred`", k.classes));
        }
        if let Some(f) =
            c.flags.iter().find(|f| [&f.name, &f.attribute, &f.about, &f.source].iter().any(|s| s.is_empty()) || f.accepts.is_empty())
        {
            return bad(format!("the flag {:?} needs a name, an attribute, a list and a source", f.name));
        }
        let two = |p: &&String| p.split('.').filter(|x| !x.is_empty()).count() != 2;
        if let Some(p) = c
            .several
            .iter()
            .chain(&c.grows)
            .flat_map(|s| &s.params)
            .chain(c.numbered.iter().flat_map(|s| &s.params))
            .chain(c.settings.iter().flat_map(|s| &s.params))
            .chain(c.reads.iter().flat_map(|s| &s.params))
            .find(two)
        {
            return bad(format!("{p:?} is not CLASS.NAME or *.NAME"));
        }
        let idle = |s: &&Setting| {
            s.min.is_none()
                && s.max.is_none()
                && s.when.is_none()
                && s.names_from.is_empty()
                && !s.same_length
                && s.needs.is_empty()
                && s.not_above.is_none()
                || s.runtime && s.min.or(s.max).is_none()
        };
        if let Some(s) = c.settings.iter().find(|s| idle(s) || s.source.is_empty() || s.evidence == Proof::Unresolved) {
            return bad(format!("{:?} needs something to agree with, a source and `confirmed` or `inferred`", s.params));
        }
        let sources = c
            .several
            .iter()
            .chain(&c.grows)
            .map(|s| &s.source)
            .chain(c.numbered.iter().map(|n| &n.source))
            .chain(c.public.iter().map(|n| &n.source))
            .chain(c.names.iter().map(|n| &n.source))
            .chain(c.custom.iter().map(|n| &n.source))
            .chain(c.lengths.iter().map(|n| &n.source))
            .chain(c.stateless.iter().map(|s| &s.source))
            .chain(c.memory.iter().map(|m| &m.source))
            .chain(c.loads.iter().map(|m| &m.source))
            .chain(c.outputs.iter().chain(&c.hierarchy).map(|m| &m.source))
            .chain(c.delays.iter().map(|m| &m.source))
            .chain(c.reads.iter().map(|m| &m.source))
            .chain(c.texts.iter().map(|m| &m.source))
            .chain(c.creation.iter().flat_map(|m| [&m.source, &m.why]))
            .chain(c.plain.iter().map(|m| &m.source));
        if sources.into_iter().any(|s| s.is_empty()) {
            return bad("every row needs a source".into());
        }
        Ok(c)
    }

    /// Corrections for this catalog. For a build that nobody reviewed only those of references, which then make a declaration doubtful and
    /// decide nothing. A catalog may be a part of the full one, so names that it lacks are left out; a test compares the file with the catalogs of
    /// the repository.
    pub fn resolve(&self, c: &Catalog) -> Resolved {
        // The switches, the connectors and the kinds of operators are the same in every build. Which operators have a switch is a warning where nobody looked. What
        // may run code counts everywhere.
        let (flags, loads, outputs) = (self.flags.clone(), self.loads.clone(), self.outputs.clone());
        let mut out = Resolved { flags, loads, outputs, ..Resolved::default() };
        (out.delays, out.hierarchy, out.texts) = (self.delays.clone(), self.hierarchy.clone(), self.texts.clone());
        (out.reads, out.grows) = (self.reads.clone(), self.grows.clone());
        (out.numbered, out.public) = (self.numbered.clone(), self.public.clone());
        // What an operator may do to a computer is no matter of the build.
        (out.several, out.creation, out.plain) = (self.several.clone(), self.creation.clone(), self.plain.clone());
        self.references(c, &mut out);
        if !self.builds.contains(&c.build) {
            out.elsewhere = Some(self.builds.join(", "));
            return out;
        }
        out.reviewed = true;
        out.custom = self.custom.clone();
        out.styles = self.styles.clone();
        out.settings = self.settings.clone();
        out.lengths = self.lengths.clone();
        out.memory = self.memory.clone();
        out.black = self.black.clone();
        (out.names, out.stateless) = (self.names.clone(), self.stateless.clone());
        for k in &self.components {
            out.components.extend(k.classes.iter().filter(|n| c.classes.contains_key(*n)).map(|n| (n.clone(), k.clone())));
        }
        out
    }

    fn references(&self, c: &Catalog, out: &mut Resolved) {
        for r in &self.references {
            for p in &r.params {
                let (class, name) = p.split_once('.').expect("checked");
                let one = c.classes.get(class).map(|k| (class, k));
                let all = c.classes.iter().filter(|_| class == "*").map(|(n, k)| (n.as_str(), k));
                for (n, k) in one.into_iter().chain(all) {
                    if k.params.get(name).is_some_and(|x| c.reference(x).is_some()) {
                        out.references.insert((n.into(), name.into()), r.clone());
                    }
                }
            }
        }
    }
}
