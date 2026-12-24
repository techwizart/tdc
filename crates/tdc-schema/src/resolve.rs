//! What a parameter really takes, where the declaration of the catalog is wider or narrower than TouchDesigner.
//!
//! The catalog keeps every declaration as it was found. `schemas/contracts.json` holds reviewed corrections, each with its evidence and only
//! for the builds that it names. `Target::reference` joins both, and everything that looks at a reference asks there.
use crate::schema::{Catalog, ParKind, Param, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
    pub about: String,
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
    pub several: Vec<Several>,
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
}

/// Corrections that apply to one catalog. Not part of the fingerprint of a target: they decide which programs are accepted, never what an
/// accepted program becomes, so lock files and confirmed networks stay valid.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    references: BTreeMap<(String, String), Correction>,
    styles: Vec<Style>,
    components: BTreeMap<String, Keeps>,
    flags: Vec<Flag>,
    several: Vec<Several>,
    settings: Vec<Setting>,
    names: Vec<Names>,
    lengths: Vec<Length>,
    stateless: Vec<Stateless>,
    memory: Vec<Memory>,
    loads: Vec<Loads>,
    black: Option<Black>,
    /// Somebody compared the corrections with this build.
    reviewed: bool,
}

/// What a reference parameter takes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reference {
    /// The restriction that the catalog declares.
    pub declared: String,
    pub accepts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refuses: Vec<String>,
    pub evidence: Proof,
    pub source: String,
    /// Takes several operators or a pattern of names, and who says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub several: Option<String>,
}

/// Whether an operator may stand in a reference parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Yes,
    /// Nobody knows for certain. Worth a warning, never an error.
    Open,
    No,
}

/// One place where the sources of the catalog disagree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub class: String,
    pub param: String,
    /// `normalized`, `confirmed`, `inferred`, `unresolved`, or `corrected` where the sources agree with each other and are both too wide or narrow.
    pub resolution: &'static str,
    /// What the catalog recorded. Empty for `corrected`.
    pub conflict: String,
    pub why: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepts: Option<Vec<String>>,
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
        if let Some(p) = c.several.iter().flat_map(|s| &s.params).chain(c.settings.iter().flat_map(|s| &s.params)).find(two) {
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
            .map(|s| &s.source)
            .chain(c.names.iter().map(|n| &n.source))
            .chain(c.lengths.iter().map(|n| &n.source))
            .chain(c.stateless.iter().map(|s| &s.source))
            .chain(c.memory.iter().map(|m| &m.source))
            .chain(c.loads.iter().map(|m| &m.source));
        if sources.into_iter().any(|s| s.is_empty()) {
            return bad("every row needs a source".into());
        }
        Ok(c)
    }

    /// Corrections for this catalog. None for a build that nobody reviewed. A catalog may be a part of the full one, so names that it lacks
    /// are left out; a test compares the file with the catalogs of the repository.
    pub fn resolve(&self, c: &Catalog) -> Resolved {
        // The switches are the same in every build. Which operators have them is a warning where nobody looked. What may run code counts everywhere.
        let mut out = Resolved { flags: self.flags.clone(), loads: self.loads.clone(), ..Resolved::default() };
        if !self.builds.contains(&c.build) {
            return out;
        }
        out.reviewed = true;
        out.styles = self.styles.clone();
        (out.several, out.settings) = (self.several.clone(), self.settings.clone());
        out.lengths = self.lengths.clone();
        out.memory = self.memory.clone();
        out.black = self.black.clone();
        (out.names, out.stateless) = (self.names.clone(), self.stateless.clone());
        for k in &self.components {
            out.components.extend(k.classes.iter().filter(|n| c.classes.contains_key(*n)).map(|n| (n.clone(), k.clone())));
        }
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
        out
    }
}

impl Target {
    pub fn with_contracts(self, c: &Contracts) -> Target {
        let resolved = c.resolve(&self.catalog);
        self.resolved(resolved)
    }

    /// Who fills components of this class, if anybody reviewed that.
    pub fn contents(&self, class: &str) -> Option<&Keeps> {
        self.sourced(class).map(|x| &x.keeps).or_else(|| self.contracts().components.get(class))
    }

    /// Switches that a program may set.
    pub fn flags(&self) -> &[Flag] {
        &self.contracts().flags
    }

    /// Whether operators of a class have a switch.
    pub fn has_flag(&self, class: &str, f: &Flag) -> Fit {
        let is = |l: &[String]| l.iter().any(|w| self.catalog.is_a(class, w));
        if is(&f.accepts) {
            Fit::Yes
        } else if is(&f.likely) || !self.contracts().reviewed {
            Fit::Open
        } else {
            Fit::No
        }
    }

    /// Whether a reference takes several operators or a pattern of names.
    pub fn several(&self, class: &str, name: &str) -> bool {
        self.reference(class, name).is_some_and(|r| r.several.is_some())
    }

    /// What the value of a parameter has to agree with. A class that lacks the other parameter of a row is another kind of operator, whose
    /// parameter only has the same name.
    pub fn settings(&self, class: &str, name: &str) -> impl Iterator<Item = &Setting> {
        let k = self.catalog.classes.get(class);
        let first = k.and_then(|k| k.params.block(name)).map_or(name.to_string(), |b| b.first);
        let class = self.host_class(class).to_string();
        let has = move |p: &String| k.is_some_and(|k| k.params.contains_key(p));
        let whole = move |s: &&Setting| {
            s.when.iter().all(|w| has(&w.param))
                && s.names_from.iter().filter(|p| !p.starts_with('@')).all(has)
                && s.not_above.iter().all(has)
                && (s.needs.is_empty() || s.needs.iter().any(has))
        };
        self.contracts().settings.iter().filter(move |s| s.params.iter().any(|p| names(p, &class, &first))).filter(whole)
    }

    /// How the channels of an operator get their names, if that is known.
    pub fn channel_names(&self, class: &str) -> Option<&Names> {
        self.contracts().names.iter().find(|n| n.classes.iter().any(|w| self.catalog.is_a(class, w)))
    }

    /// How many samples or pixels an operator has, if that is known.
    pub fn length(&self, class: &str) -> Option<&Length> {
        self.contracts().lengths.iter().find(|n| n.classes.iter().any(|w| self.catalog.is_a(class, w)))
    }

    /// What makes an operator of this class lose the image that it keeps.
    pub fn memory(&self, class: &str) -> Option<&Memory> {
        self.contracts().memory.iter().find(|m| m.classes.iter().any(|c| c == class))
    }

    /// Whether TouchDesigner itself loads the file that this parameter names, with all code in it.
    pub fn loads(&self, class: &str, param: &str) -> bool {
        let row = |l: &Loads| l.params.iter().any(|p| p == param) && l.classes.iter().any(|w| self.catalog.is_a(class, w));
        self.contracts().loads.iter().any(row)
    }

    pub fn black(&self) -> Option<&Black> {
        self.contracts().black.as_ref()
    }

    /// Whether a field is a switch that belongs to the person once the operator exists.
    pub fn is_personal(&self, field: &str) -> bool {
        let name = field.strip_prefix("par.").unwrap_or(field).strip_prefix("@flag.");
        name.is_some_and(|n| self.flags().iter().any(|f| f.personal && f.attribute == n))
    }

    /// Whether operators of this class are known to keep nothing between two cooks.
    pub fn stateless(&self, class: &str) -> bool {
        self.contracts().stateless.iter().any(|s| s.classes.iter().any(|c| c == class))
    }

    /// Whether this value of a flag is one that somebody chose and that changes a result.
    pub fn chosen(&self, class: &str, f: &Flag, value: bool) -> bool {
        f.plain == Some(!value) && (f.plain_of.is_empty() || f.plain_of.iter().any(|w| self.catalog.is_a(class, w)))
    }

    /// The contract of a reference parameter. `None` for every other parameter.
    pub fn reference(&self, class: &str, name: &str) -> Option<Reference> {
        let k = self.catalog.classes.get(class)?;
        let declared = self.catalog.reference(k.params.get(name)?)?.to_string();
        let first = k.params.block(name).map_or(name.to_string(), |b| b.first);
        let class = self.host_class(class);
        let several = self.contracts().several.iter().find(|s| s.params.iter().any(|p| names(p, class, &first))).map(|s| s.source.clone());
        Some(match self.contracts().references.get(&(class.to_string(), first)) {
            Some(r) => Reference {
                declared,
                accepts: r.accepts.clone(),
                refuses: r.refuses.clone(),
                evidence: r.evidence,
                source: r.source.clone(),
                several,
            },
            None => Reference {
                accepts: vec![declared.clone()],
                source: format!("declared in the catalog for {}", self.catalog.target()),
                declared,
                refuses: vec![],
                evidence: Proof::Unresolved,
                several,
            },
        })
    }

    /// Value shape of a parameter, with the corrections. `Catalog::kind` gives the bare declaration.
    pub fn kind(&self, class: &str, name: &str) -> ParKind {
        if let Some(r) = self.reference(class, name) {
            return ParKind::Ref(r.accepts);
        }
        self.catalog.classes.get(class).and_then(|k| k.params.get(name)).map_or(ParKind::Unknown, |p| self.catalog.kind(p))
    }

    /// Whether an operator of `source`, a class or a family, may stand in the reference parameter `class.name`.
    pub fn fit(&self, class: &str, name: &str, source: &str) -> Fit {
        let Some(r) = self.reference(class, name) else { return Fit::No };
        let is = |l: &[String]| l.iter().any(|w| self.catalog.is_a(source, w));
        if is(&r.refuses) {
            return Fit::No;
        }
        if is(&r.accepts) {
            return Fit::Yes;
        }
        let declared = self.catalog.is_a(source, &r.declared);
        // A general source, such as any 3D object, may turn out to be one of the listed classes.
        let wider = r.accepts.iter().any(|w| self.catalog.is_a(w, source));
        if declared && (wider || r.evidence == Proof::Inferred) { Fit::Open } else { Fit::No }
    }

    /// Everything about one parameter that the sources of the catalog tell in different ways.
    pub fn findings_of(&self, class: &str, name: &str, p: &Param) -> Vec<Finding> {
        let r = self.reference(class, name).filter(|r| r.evidence != Proof::Unresolved);
        let find = |resolution, conflict: &str, why: String, accepts| Finding {
            class: class.into(),
            param: name.into(),
            resolution,
            conflict: conflict.into(),
            why,
            accepts,
        };
        let corrected = |r: &Reference, c: &str, how: &'static str| find(how, c, r.source.clone(), Some(r.accepts.clone()));
        if p.conflicts.is_empty() {
            return r.iter().filter(|r| r.accepts != [r.declared.clone()]).map(|r| corrected(r, "", "corrected")).collect();
        }
        let one = |c: &String| {
            // Only the first kind of conflict is about styles; the others are about lists of menus.
            let styles =
                p.style.as_ref().zip(p.help_style.as_ref()).filter(|(a, b)| a != b && c.contains(a.as_str()) && c.contains(b.as_str()));
            let Some((a, b)) = styles else { return find("unresolved", c, "the items of the menu are not known".into(), None) };
            if let Some(r) = &r {
                return corrected(r, c, if r.evidence == Proof::Confirmed { "confirmed" } else { "inferred" });
            }
            match self.contracts().styles.iter().find(|s| s.declared == *a && s.help.contains(b)) {
                Some(Style { why: None, .. }) => find("normalized", c, "two spellings of one style".into(), None),
                Some(Style { why: Some(w), .. }) => find("inferred", c, w.clone(), None),
                None => find("unresolved", c, "the declared style is used as it is".into(), None),
            }
        };
        p.conflicts.iter().map(one).collect()
    }

    pub fn findings(&self) -> Vec<Finding> {
        let of =
            |(n, k): (&String, &crate::schema::Class)| k.params.iter().flat_map(|(p, x)| self.findings_of(n, p, x)).collect::<Vec<_>>();
        self.catalog.classes.iter().flat_map(of).collect()
    }

    /// The report of `tdl schema conflicts`. Rows with the same explanation are joined unless `all` asks for every one.
    pub fn conflicts(&self, all: bool) -> Value {
        let rows = self.findings();
        let mut counts: BTreeMap<&str, usize> =
            ["normalized", "confirmed", "inferred", "unresolved", "corrected"].into_iter().map(|k| (k, 0)).collect();
        rows.iter().for_each(|r| *counts.get_mut(r.resolution).expect("listed") += 1);
        let total: usize = self.catalog.classes.values().flat_map(|k| k.params.values()).map(|p| p.conflicts.len()).sum();
        let mut out = json!({"target": self.catalog.target(), "discrepancies": total, "resolutions": counts});
        if all {
            out["parameters"] = json!(rows);
            return out;
        }
        let group = |keep: &dyn Fn(&Finding) -> bool| {
            // Rows that differ only in the parameter are one entry.
            let mut by: BTreeMap<String, (Value, Vec<String>)> = BTreeMap::new();
            for r in rows.iter().filter(|r| keep(r)) {
                let mut v = json!({"resolution": r.resolution, "why": r.why});
                if !r.conflict.is_empty() {
                    v["conflict"] = json!(r.conflict);
                }
                if let Some(a) = &r.accepts {
                    v["accepts"] = json!(a);
                }
                by.entry(v.to_string()).or_insert((v, vec![])).1.push(format!("{}.{}", r.class, r.param));
            }
            let row = |(mut v, params): (Value, Vec<String>)| {
                v["parameters"] = json!(params);
                v
            };
            by.into_values().map(row).collect::<Vec<Value>>()
        };
        out["unresolved"] = json!(group(&|r| r.resolution == "unresolved"));
        out["references"] = json!(group(&|r| r.accepts.is_some()));
        out
    }
}

/// Whether `CLASS.NAME` of a row, with its wildcards, means this parameter.
fn names(row: &str, class: &str, name: &str) -> bool {
    let Some((c, n)) = row.split_once('.') else { return false };
    (c == "*" || c == class) && n.strip_suffix('*').map_or(n == name, |start| name.starts_with(start))
}

/// Whether a text that stands for operators is a pattern of names, such as `geo* ^geo7`, and not a list of them.
pub fn is_pattern(text: &str) -> bool {
    text.split_whitespace().any(|w| !w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '.')))
}

/// Names that a text such as `t[xyz] chan[1-3]` stands for. `None` where they depend on what is there.
pub fn expand_names(text: &str) -> Option<Vec<String>> {
    let mut out = vec![];
    for w in text.split_whitespace() {
        let mut row = vec![String::new()];
        let mut rest = w;
        while let Some((plain, more)) = rest.split_once('[') {
            let (set, after) = more.split_once(']')?;
            let choice: Vec<String> = if set.chars().all(|c| c.is_ascii_alphabetic()) && !set.is_empty() {
                set.chars().map(String::from).collect()
            } else {
                numbers(set)?
            };
            row = row.iter().flat_map(|a| choice.iter().map(move |b| format!("{a}{plain}{b}"))).collect();
            if row.len() + out.len() > 4096 {
                return None;
            }
            rest = after;
        }
        row.iter_mut().for_each(|a| a.push_str(rest));
        out.extend(row);
    }
    out.iter().all(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '.' | ':'))).then_some(out)
}

/// `1,3,0-10:2`
fn numbers(set: &str) -> Option<Vec<String>> {
    let mut out = vec![];
    for part in set.split(',') {
        let (range, step) = part.split_once(':').unwrap_or((part, "1"));
        let (a, b) = range.split_once('-').unwrap_or((range, range));
        let (a, b, step): (u32, u32, u32) = (a.parse().ok()?, b.parse().ok()?, step.parse().ok()?);
        if step == 0 || a > b || (b - a) / step > 4096 {
            return None;
        }
        out.extend((a..=b).step_by(step as usize).map(|i| i.to_string()));
    }
    Some(out)
}

/// Families and classes in words: `CHOP, DAT or SOP`.
pub fn any_of(list: &[String]) -> String {
    match list {
        [] => "nothing".into(),
        [one] if one == "OP" => "operator".into(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} or {last}", first.join(", ")),
    }
}
