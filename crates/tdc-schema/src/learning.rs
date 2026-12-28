//! What `tdl schema learn` may ask a running TouchDesigner, and what it keeps of an answer: the reviewed rules in `schemas/learning.json`, and the texts
//! that somebody accepted before. Only that command and `schema audit` need them. A program is compiled with what came of them, the catalog.
use crate::learned::Answers;
use crate::resolve::{Contents, Proof, Several, Stateless, names};
use crate::schema::{Catalog, Class, Evidence, Fact, ParKind, Param, Target};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tdc_syntax::diag::{Diagnostic, Res};

/// File in the schema directory.
pub const FILE: &str = "learning.json";
const FORMAT: &str = "tdl.learning/1";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Learning {
    pub format: String,
    /// What an operator may do to a computer. No matter of the build.
    pub creation: Vec<Risk>,
    /// Operators that declare no parameter of their own, although there is nothing to hide.
    pub plain: Vec<Stateless>,
    /// Menus of which the help says that their items follow something else, such as another parameter, a file or a device.
    pub grows: Vec<Several>,
    pub numbered: Vec<Numbered>,
    /// Texts of accepted answers, by the name of their parameter. See `review`.
    #[serde(skip)]
    reviewed: BTreeMap<String, BTreeSet<String>>,
    /// Operators of which somebody made a throw-away one before: those of `Ports`.
    #[serde(skip)]
    pub(crate) made: BTreeSet<String>,
}

/// Smallest and largest number of inputs, counted in one running TouchDesigner. `schema generate` writes them into a catalog, and nobody else needs the file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ports {
    pub format: String,
    pub build: String,
    pub platform: String,
    pub evidence: String,
    pub classes: BTreeMap<String, [u32; 2]>,
}

impl Ports {
    /// File in the schema directory.
    pub const FILE: &str = "ports.json";
    pub const FORMAT: &str = "tdl.ports/1";

    pub fn parse(text: &str) -> Res<Ports> {
        let bad = |m: String| Diagnostic::error("E401", format!("{}: {m}", Self::FILE));
        let p: Ports = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        if p.format == Self::FORMAT { Ok(p) } else { Err(bad(format!("unsupported format `{}`", p.format))) }
    }

    /// Gives a catalog the numbers: as a fact for the build and platform that was asked, and as a hint for any other.
    pub fn fill(&self, c: &mut Catalog) {
        let from = format!("{} {}", self.build, self.platform);
        let evidence = if from == c.target() { Evidence::Observed } else { Evidence::Hint };
        for (n, value) in &self.classes {
            if let Some(k) = c.classes.get_mut(n) {
                k.inputs = Some(Fact { value: *value, evidence, source: format!("TouchDesigner {from}") });
            }
        }
    }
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
    /// Operators of which somebody reviewed that such a parameter means something else there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    /// Operators whose parameters do not show it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    pub source: String,
}

/// Menus whose items have numbers and no names. That a new operator lists nothing is no proof of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbered {
    pub params: Vec<String>,
    /// Where somebody saw it, as `2025.33230 Windows`. It says nothing about another build or platform.
    pub targets: Vec<String>,
    /// The highest number.
    pub most: u32,
    pub source: String,
}

impl Learning {
    pub fn parse(text: &str) -> Res<Learning> {
        let bad = |m: String| Diagnostic::error("E401", format!("{FILE}: {m}"));
        let c: Learning = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        if c.format != FORMAT {
            return Err(bad(format!("unsupported format `{}`, this version reads `{FORMAT}`", c.format)));
        }
        let params = || c.grows.iter().flat_map(|r| &r.params).chain(c.numbered.iter().flat_map(|r| &r.params));
        if let Some(p) = params().find(|p| p.split('.').filter(|x| !x.is_empty()).count() != 2) {
            return Err(bad(format!("{p:?} is not CLASS.NAME or *.NAME")));
        }
        let explained = c.creation.iter().all(|r| !r.source.is_empty() && !r.why.is_empty())
            && c.plain.iter().all(|r| !r.source.is_empty())
            && c.grows.iter().all(|r| !r.source.is_empty())
            && c.numbered.iter().all(|r| !r.source.is_empty() && !r.targets.is_empty());
        if !explained {
            return Err(bad("every row needs a source, and one of `numbered` the targets where it was seen".into()));
        }
        Ok(c)
    }

    /// Counts the texts of accepted answers as reviewed: they went through the same filter, or a person wrote them there, and they are in the file
    /// already. That proves only that such a text is no secret, and only for a parameter of the same name. It is no evidence for a fact.
    pub fn review(&mut self, a: &Answers) {
        // A stand-in for TouchDesigner says anything.
        for (n, p) in a.classes.values().flat_map(|k| &k.params).filter(|_| !a.modeled) {
            let texts = p.menu.iter().chain(&p.menu_labels).flatten().map(String::as_str).chain(p.default.as_str());
            self.reviewed.entry(n.clone()).or_default().extend(texts.map(String::from));
        }
    }

    pub fn is_reviewed(&self, name: &str, text: &str) -> bool {
        self.reviewed.get(name).is_some_and(|all| all.contains(text))
    }

    /// Whether no list of the items of a menu is complete.
    pub fn grows(&self, class: &str, name: &str) -> bool {
        self.grows.iter().any(|r| r.params.iter().any(|p| names(p, class, name)))
    }

    /// The highest number of a menu whose items have no names. One that grows has none.
    pub fn numbers(&self, c: &Catalog, class: &str, name: &str) -> Option<u32> {
        let mut rows = self.numbered.iter().filter(|r| r.targets.contains(&c.target()));
        rows.find(|r| r.params.iter().any(|p| names(p, class, name))).filter(|_| !self.grows(class, name)).map(|r| r.most)
    }
}

/// Whether a throw-away operator of a class does any harm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Creation {
    Harmless,
    /// Nothing speaks against it, and nothing shows that somebody made one before.
    Unknown(String),
    /// It may open devices, use the network, read files or run code. Each reason names what shows it.
    Risky(Vec<String>),
}

/// Page that nearly every operator of a family has.
const SHARED: &str = "Common";

impl Creation {
    /// What a person says yes to before such an operator is made.
    pub fn approval(class: &str) -> String {
        format!("create:{class}")
    }
}

impl Risk {
    fn sees(&self, name: &str, ty: &str) -> bool {
        self.types.iter().any(|t| t == ty) || self.params.iter().any(|p| p.strip_prefix('*').map_or(p == name, |end| name.ends_with(end)))
    }
}

impl Learning {
    /// Which operators of a target may be made only to look at them. The answer comes from the declared parameters, the rules for code and the reviewed
    /// components, so it also covers operators that nobody heard of when this was written.
    pub fn creations<'a>(&self, t: &'a Target) -> BTreeMap<&'a str, Creation> {
        // What every class of a family has, such as the path of an external file, says nothing about one of them.
        let mut shared: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for k in t.catalog.classes.values().filter(|k| !k.is_custom()) {
            let names = || k.params.keys().map(String::as_str);
            shared.entry(&k.family).and_modify(|s| s.retain(|p| k.params.contains_key(p))).or_insert_with(|| names().collect());
        }
        let one = |(n, k): (&'_ String, &'_ Class)| self.creation_of(t, n, k, shared.get(k.family.as_str()));
        t.catalog.classes.iter().map(|(n, k)| (n.as_str(), one((n, k)))).collect()
    }

    fn creation_of(&self, t: &Target, class: &str, k: &Class, shared: Option<&BTreeSet<&str>>) -> Creation {
        let (rules, code) = (&self.creation, &t.adapters.code);
        if rules.is_empty() {
            return Creation::Unknown(format!("{FILE} of this schema directory does not say which operators are harmless"));
        }
        let mut why: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        if code.runs_code(class) {
            why.entry("it runs code").or_default();
        }
        let contents = t.contents(class);
        if contents.is_some_and(|c| c.contents == Contents::Own) {
            why.entry("TouchDesigner fills it itself").or_default();
        }
        for r in rules.iter().filter(|r| r.classes.iter().any(|c| c == class)) {
            why.entry(&r.why).or_default();
        }
        // The parameters of plugins begin with a capital.
        let own: Vec<(String, &Param)> = k
            .params
            .iter()
            .filter(|(n, _)| !shared.is_some_and(|s| s.contains(n.as_str())))
            .map(|(n, p)| (n.to_ascii_lowercase(), p))
            .collect();
        for (n, p) in &own {
            let kind = t.catalog.kind(p);
            if code.carries_code(class, n, &kind) {
                why.entry("it may run code").or_default().push(n);
            }
            if t.loads(class, n) {
                why.entry("it loads a component").or_default().push(n);
            }
            // The name of a reference says what the other operator is, not what this one does.
            if !matches!(kind, ParKind::Ref(_)) {
                rules
                    .iter()
                    .filter(|r| r.sees(n, &p.ty) && !r.except.iter().any(|c| c == class))
                    .for_each(|r| why.entry(&r.why).or_default().push(n));
            }
        }
        if !why.is_empty() {
            let list = |v: &[&str]| v.iter().take(3).map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
            return Creation::Risky(
                why.iter().map(|(w, v)| if v.is_empty() { w.to_string() } else { format!("{w}: {}", list(v)) }).collect(),
            );
        }
        let component = k.family == "COMP";
        let reviewed = contents.is_some_and(|c| c.contents == Contents::Program && c.evidence == Proof::Confirmed)
            || self.plain.iter().any(|r| r.classes.iter().any(|c| c == class));
        // Without a parameter of its own the declaration hides what the operator does.
        let shows = !component && own.iter().any(|(_, p)| p.page != SHARED);
        if reviewed || shows && self.made.contains(class) {
            return Creation::Harmless;
        }
        Creation::Unknown(
            match (component, shows) {
                (true, _) => "nobody reviewed what TouchDesigner puts into a new one",
                (_, false) => "it declares no parameter of its own, so nobody sees what it does",
                _ => "nobody made a throw-away one before",
            }
            .into(),
        )
    }
}
