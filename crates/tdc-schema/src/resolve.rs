//! What a parameter really takes, where the declaration of the catalog is wider or narrower than TouchDesigner.
//!
//! The catalog keeps every declaration as it was found. `schemas/contracts.json` holds reviewed corrections, each with its evidence and only
//! for the builds that it names. `Target::reference` joins both, and everything that looks at a reference asks there.
mod contracts;
mod creation;
mod findings;
mod states;
mod values;

pub use contracts::{
    Black, Contents, Contracts, Correction, Custom, Delays, FILE, FORMAT, Flag, Gives, Keeps, Length, LengthRule, Loads, Memory, NameRule,
    Names, Numbered, Proof, Public, Reads, Risk, Setting, Several, Stateless, Style, Texts, When,
};
pub use creation::Creation;
pub use findings::{Finding, Resolution};
pub use states::{Facts, State, Tally};
pub use values::{Ends, Item, Limit, Wires, switch};

use crate::schema::{ParKind, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Corrections that apply to one catalog. Not part of the fingerprint of a target: they decide which programs are accepted, never what an
/// accepted program becomes, so lock files and confirmed networks stay valid.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    references: BTreeMap<(String, String), Correction>,
    styles: Vec<Style>,
    components: BTreeMap<String, Keeps>,
    flags: Vec<Flag>,
    several: Vec<Several>,
    grows: Vec<Several>,
    numbered: Vec<Numbered>,
    public: Option<Public>,
    settings: Vec<Setting>,
    names: Vec<Names>,
    lengths: Vec<Length>,
    stateless: Vec<Stateless>,
    pub(crate) custom: Vec<Custom>,
    memory: Vec<Memory>,
    loads: Vec<Loads>,
    black: Option<Black>,
    outputs: Vec<Gives>,
    delays: Vec<Delays>,
    reads: Vec<Reads>,
    hierarchy: Vec<Gives>,
    texts: Vec<Texts>,
    creation: Vec<Risk>,
    plain: Vec<Stateless>,
    /// The builds that somebody compared with the corrections, where this one is not among them. Then a correction only makes a declaration
    /// doubtful.
    elsewhere: Option<String>,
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

impl Resolved {
    /// Everything here that decides what a program may contain, without the words that explain it.
    fn facts(&self) -> Value {
        // Styles only sort the report of conflicts.
        let Resolved {
            references,
            styles: _,
            components,
            flags,
            several,
            settings,
            names,
            lengths,
            stateless,
            custom,
            memory,
            loads,
            black,
            outputs,
            delays,
            reads,
            hierarchy,
            texts,
            // These decide what is asked and how an answer is noted, not what is accepted. A noted answer is part of the catalog.
            grows: _,
            numbered: _,
            public: _,
            creation: _,
            plain: _,
            elsewhere,
            reviewed,
        } = self;
        let references: BTreeMap<String, &Correction> = references.iter().map(|((c, p), r)| (format!("{c}.{p}"), r)).collect();
        let mut v = json!({"references": references, "components": components, "flags": flags, "several": several, "settings": settings, "names": names,
            "lengths": lengths, "stateless": stateless, "custom": custom, "memory": memory, "loads": loads, "black": black, "outputs": outputs,
            "delays": delays, "reads": reads, "hierarchy": hierarchy, "texts": texts, "doubtful": elsewhere.is_some(), "reviewed": reviewed});
        for rows in v.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
            // Only of a row itself: deeper down such a name may be a parameter.
            let plain = |row: &mut Value| {
                if let Some(m) = row.as_object_mut() {
                    ["source", "about", "brings"].iter().for_each(|k| drop(m.remove(*k)));
                }
            };
            match rows {
                Value::Array(a) => a.iter_mut().for_each(plain),
                Value::Object(m) if m.contains_key("source") => m.retain(|k, _| k != "source"),
                Value::Object(m) => m.values_mut().for_each(plain),
                _ => plain(rows),
            }
        }
        v
    }
    pub(crate) fn unreviewed(&self, build: &str) -> Option<String> {
        let from = self.elsewhere.as_ref()?;
        Some(format!(
            "the contracts of parameters were reviewed for {from}, not for {build}; there a correction only makes a declaration doubtful"
        ))
    }
}

impl Target {
    /// Digests of the facts that the fingerprint does not cover, by name: they decide which programs are accepted, never what an accepted one
    /// becomes. `tdl lock` pins them.
    pub fn facts(&self) -> BTreeMap<String, String> {
        let digest = |v: Value| crate::canon::digest(&v);
        let ports = self.ports();
        let mut out = BTreeMap::from([
            ("contracts".to_string(), digest(self.contracts().facts())),
            ("ports".to_string(), digest(json!([ports.build, ports.platform, ports.classes]))),
        ]);
        let tox: BTreeMap<&String, Value> =
            self.sources().iter().map(|(n, x)| (n, json!([x.tox.path, x.tox.sha256, x.tox.class, x.tox.inputs, x.tox.outputs]))).collect();
        if !tox.is_empty() {
            out.insert("components".into(), digest(json!(tox)));
        }
        out
    }

    pub fn with_contracts(self, c: &Contracts) -> Target {
        let resolved = c.resolve(&self.catalog);
        self.resolved(resolved)
    }

    /// Who fills components of this class, if anybody reviewed that.
    pub fn contents(&self, class: &str) -> Option<&Keeps> {
        self.sourced(class).map(|x| &x.keeps).or_else(|| self.contracts().components.get(class))
    }

    /// Custom parameters that the host gives to every operator of this class.
    pub fn custom(&self, class: &str) -> BTreeMap<String, crate::schema::Param> {
        self.contracts().custom.iter().filter(|c| c.class == class).flat_map(|c| c.params.clone()).collect()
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

    /// Whether somebody reviewed that the items of a menu follow something else, so that no list of them is complete.
    pub fn menu_grows(&self, class: &str, name: &str) -> bool {
        self.contracts().grows.iter().any(|s| s.params.iter().any(|p| names(p, class, name)))
    }

    /// The highest number of a menu whose items have no names, if somebody reviewed that it is one. One that grows has no highest number.
    pub fn menu_numbers(&self, class: &str, name: &str) -> Option<u32> {
        let row = self.contracts().numbered.iter().find(|s| s.params.iter().any(|p| names(p, class, name)));
        row.filter(|_| !self.menu_grows(class, name)).map(|s| s.most)
    }

    /// Whether a word that no help names was reviewed as one of TouchDesigner.
    pub fn reviewed_word(&self, word: &str) -> bool {
        self.contracts().public.as_ref().is_some_and(|p| p.words.contains(word))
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

    /// Why operators of a class are known to have an output, if they are.
    pub fn gives(&self, class: &str) -> Option<&str> {
        let own = self.adapters.classes.get(class).filter(|c| c.outputs > 0).map(|c| &c.evidence);
        let rule = || self.contracts().outputs.iter().find(|g| self.is_one_of(class, g)).map(|g| &g.source);
        own.or_else(rule).map(String::as_str)
    }

    /// Whether a reference reads what the other operator had one frame before.
    pub fn delays(&self, class: &str, param: &str) -> bool {
        let named = |l: &[String], x: &str| l.iter().any(|y| y == x);
        self.adapters.classes.get(class).is_some_and(|k| named(&k.delayed_params, param))
            || self.contracts().delays.iter().any(|d| named(&d.classes, class) && named(&d.params, param))
    }

    /// What a reference reads of the operator that it names, where that is not all of it.
    pub fn reads(&self, class: &str, param: &str) -> Option<&Reads> {
        let class = self.host_class(class);
        self.contracts().reads.iter().find(|r| r.params.iter().any(|p| names(p, class, param)))
    }

    /// The parameter that the help calls by another name.
    pub(crate) fn called(&self, class: &str, name: &str) -> Option<&str> {
        let class = self.host_class(class);
        let mut all = self.contracts().references.iter().filter(|((c, _), r)| c == class && r.called.iter().any(|x| x == name));
        all.next().map(|((_, p), _)| p.as_str())
    }

    /// Whether wires bring what the other operator had one frame before.
    pub fn delays_wires(&self, class: &str) -> bool {
        self.contracts().delays.iter().any(|d| d.wires && d.classes.iter().any(|c| c == class))
    }

    fn is_one_of(&self, class: &str, g: &Gives) -> bool {
        g.classes.iter().any(|w| self.catalog.is_a(class, w)) && !g.except.iter().any(|c| c == class)
    }

    /// Whether a component of `class` can stand under one of `above`, a class or a family, by a wire from the bottom of that one to its top.
    /// Without `above`: whether it can stand under any.
    pub fn stands_under(&self, class: &str, above: Option<&str>) -> Fit {
        let is = |c: &str, g: &&Gives| self.is_one_of(c, g);
        let Some(kind) = self.contracts().hierarchy.iter().find(|g| is(class, g)) else { return Fit::No };
        match above {
            Some(a) if is(a, &kind) => Fit::Yes,
            // A general component may be one of that kind.
            Some(a) if !["COMP", "OP"].contains(&a) => Fit::No,
            Some(_) => Fit::Open,
            None => Fit::Yes,
        }
    }

    /// How the content of an operator is written, if somebody writes it.
    pub fn text(&self, class: &str) -> Option<&Texts> {
        self.contracts().texts.iter().find(|t| t.classes.iter().any(|c| c == class))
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
        let c = self.contracts();
        let several = c.several.iter().find(|s| s.params.iter().any(|p| names(p, class, &first))).map(|s| s.source.clone());
        Some(match c.references.get(&(class.to_string(), first)).filter(|_| c.elsewhere.is_none()) {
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

    /// A correction that nobody compared with this build.
    fn other_builds(&self, class: &str, name: &str) -> Option<&Correction> {
        let k = self.catalog.classes.get(class)?;
        let first = k.params.block(name).map_or(name.to_string(), |b| b.first);
        let c = self.contracts();
        c.references.get(&(self.host_class(class).to_string(), first)).filter(|_| c.elsewhere.is_some())
    }

    /// Whether an operator of `source`, a class or a family, may stand in the reference parameter `class.name`.
    pub fn fit(&self, class: &str, name: &str, source: &str) -> Fit {
        let Some(r) = self.reference(class, name) else { return Fit::No };
        let is = |l: &[String]| l.iter().any(|w| self.catalog.is_a(source, w));
        if let Some(c) = self.other_builds(class, name) {
            return match (self.catalog.is_a(source, &r.declared), is(&c.accepts) && !is(&c.refuses)) {
                (true, true) => Fit::Yes,
                (false, false) => Fit::No,
                _ => Fit::Open,
            };
        }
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
}

/// Whether `CLASS.NAME` of a row, with its wildcards, means this parameter.
fn names(row: &str, class: &str, name: &str) -> bool {
    // Asked for every row and parameter of a program, so a row of another class has to be dismissed at once.
    let of = |c: &str| row.strip_prefix(c)?.strip_prefix('.');
    let Some(n) = of(class).or_else(|| of("*")) else { return false };
    n.strip_suffix('*').map_or(n == name, |start| name.starts_with(start))
}

#[cfg(test)]
#[test]
fn a_row_means_the_parameters_of_its_class() {
    for (row, class, name, want) in [
        ("mathCHOP.gain", "mathCHOP", "gain", true),
        ("mathCHOP.gain", "mathCHOP", "gain2", false),
        ("mathCHOP.gain*", "mathCHOP", "gain2", true),
        ("mathCHOP.gain", "math", "gain", false),
        ("math.gain", "mathCHOP", "gain", false),
        ("*.gain", "mathCHOP", "gain", true),
        ("*.*", "mathCHOP", "gain", true),
        ("*.gain", "", "gain", true),
        ("*CHOP.gain", "mathCHOP", "gain", false),
        ("mathCHOP", "mathCHOP", "", false),
    ] {
        assert_eq!(names(row, class, name), want, "{row} {class}.{name}");
    }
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
