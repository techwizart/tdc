//! Versioned operator catalogs and adapter contracts, both loaded as data.
mod adapters;
mod coverage;
mod diff;
mod discrepancy;
mod import;
mod texts;

pub use adapters::{ADAPTER_FORMAT, Adapters, Capability, Contract};
pub use diff::{Change, Differences, Side, TypeChange, What, diff};
pub use discrepancy::{Cause, Discrepancy, Outcome, Property};
pub use import::{BORROWED, NEIGHBOURS, QUOTES, REPEATED};
pub use texts::{TEXTS_ENDING, TEXTS_FORMAT, Texts, Told, shorten};

use crate::canon::{canonical, canonical_object, digest, sha256_hex};
use crate::learned::Answers;
use crate::resolve::Resolved;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const CATALOG_FORMAT: &str = "tdl.catalog/1";
/// Ending of the file with the bare declarations, in place of `.json`.
pub const DECLARED_ENDING: &str = ".declared.json";
/// What the interface files write where they name no type: the base class of all others. Two parameters with it have nothing in common.
pub const GENERIC: &str = "Par";
/// Entry of the provenance of a catalog whose files are of another build or platform than its name says.
pub const LABEL: &str = "label";

/// How strongly a property is known. `certain` and `measured` say what may follow from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum Evidence {
    #[default]
    Unknown,
    Hint,
    Declared,
    Observed,
    VerifiedContract,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact<T> {
    pub value: T,
    pub evidence: Evidence,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    /// Names that a program writes. For a text with a menu they are only suggestions.
    pub values: Vec<String>,
    /// A closed menu rejects other values; an open one only warns.
    pub closed: bool,
    pub evidence: Evidence,
    pub source: String,
    /// The highest number of an item, where the items have no names and somebody reviewed that. `values` is empty then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbers: Option<u32>,
    /// What the interface shows for a name, where that differs from it. Not part of a fingerprint.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

impl Menu {
    /// Whether the list is that of other classes, because the help of this one has none.
    pub fn is_borrowed(&self) -> bool {
        self.source.starts_with(BORROWED)
    }

    /// Whether the items have numbers and no names. A program writes the number as text, such as `"15"` for a mask of four channels.
    pub fn is_numbered(&self) -> bool {
        self.numbers.is_some()
    }

    /// The name behind a label, for people who write what they see.
    pub fn named(&self, label: &str) -> Option<&str> {
        self.labels.iter().find(|(_, l)| l.eq_ignore_ascii_case(label)).map(|(n, _)| n.as_str())
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// JSON of a file with one line for each class, so that a comparison of two versions shows the classes that changed.
pub(crate) fn by_class<T: Serialize>(file: &impl Serialize, classes: &BTreeMap<String, T>) -> String {
    let mut head = json!(file);
    head.as_object_mut().map(|h| h.remove("classes"));
    let head = head.to_string();
    let rows = classes.iter().map(|(n, k)| format!("{}:{}", json!(n), serde_json::to_string(k).expect("a class serializes")));
    format!("{},\"classes\":{{\n{}\n}}}}\n", head.strip_suffix('}').unwrap_or(&head), rows.collect::<Vec<_>>().join(",\n"))
}

/// Takes what only explains out of the JSON of a parameter, so that a better text is no other fact. Of a discrepancy the words count.
fn without_texts(param: &mut Value) {
    if let Some(m) = param.get_mut("menu").and_then(Value::as_object_mut) {
        m.remove("labels");
    }
    let Some(p) = param.as_object_mut() else { return };
    if let Some(c) = p.get_mut("conflicts").and_then(Value::as_array_mut) {
        c.iter_mut().filter(|c| c.is_object()).for_each(|c| *c = c["text"].take());
        c.retain(|c| c.as_str().is_none_or(|c| Discrepancy::from(c.to_string()).cause != Cause::Items));
        if c.is_empty() {
            p.remove("conflicts");
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Param {
    #[serde(rename = "type")]
    pub ty: String,
    pub page: String,
    /// Name on the parameter page, where a running TouchDesigner told it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Style named by the parameter help. Kept beside the declared one, never merged into it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<Menu>,
    /// Absent means unknown, not "no default".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Fact<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Fact<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Fact<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<Discrepancy>,
    /// Only scripts of a person can set it, as a running TouchDesigner told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// Facts, by name, that a running TouchDesigner told only for one operator. They are unknown for the class.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dynamic: Vec<String>,
    /// Facts, by name, that a running TouchDesigner told and that were left out, because they may name something on one computer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filtered: Vec<String>,
}

/// What a running TouchDesigner of this build and platform told about the class itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observed {
    /// Smallest and largest number of inputs, and the number of outputs. Absent for components, whose contents decide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<u32>,
    /// `text` or `table` where a person writes the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Has a connector at the top and one at the bottom.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hangs: bool,
    /// Parameters that no declaration names. Everything about them comes from the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Number of parameters that the answer has and the catalog leaves out: hidden ones, and those that only one of two operators had.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: usize,
    pub source: String,
}

/// Parameters of a class. A catalog lists only the first block of a numbered sequence, such as `const0value`; the others are declared the
/// same way, so `get` and `contains_key` also know `const1value`, `const2value` and so on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Params(BTreeMap<String, Param>);

/// One parameter of a later block of a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub sequence: String,
    pub index: u32,
    /// The same parameter in the first block.
    pub first: String,
}

impl Params {
    pub const SEQUENCE: &str = "ParSequence";
    pub fn get(&self, name: &str) -> Option<&Param> {
        self.0.get(name).or_else(|| self.0.get(&self.block(name)?.first))
    }
    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    /// The later block that `name` belongs to. `None` for everything that the catalog lists itself.
    pub fn block(&self, name: &str) -> Option<Block> {
        if self.0.contains_key(name) {
            return None;
        }
        self.0.iter().filter(|(_, p)| p.ty == Self::SEQUENCE).find_map(|(s, _)| {
            let rest = name.strip_prefix(s.as_str())?;
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let index = rest[..digits].parse().ok().filter(|_| digits <= 3 && !rest.starts_with('0'))?;
            let first = format!("{s}0{}", &rest[digits..]);
            self.0.contains_key(&first).then(|| Block { sequence: s.clone(), index, first })
        })
    }
}

impl std::ops::Deref for Params {
    type Target = BTreeMap<String, Param>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Params {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<'a> IntoIterator for &'a Params {
    type Item = (&'a String, &'a Param);
    type IntoIter = std::collections::btree_map::Iter<'a, String, Param>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl FromIterator<(String, Param)> for Params {
    fn from_iter<I: IntoIterator<Item = (String, Param)>>(i: I) -> Params {
        Params(i.into_iter().collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Class {
    pub family: String,
    pub parent: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// Input indices mentioned by the help page. Not a maximum input count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_indices_hint: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_inputs_hint: Option<u32>,
    pub params: Params,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<String>>,
    /// Absent where nobody asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<Observed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub format: String,
    pub build: String,
    pub platform: String,
    pub provenance: BTreeMap<String, String>,
    /// Parameter type name to its declared Python base annotation.
    pub types: BTreeMap<String, String>,
    pub unknown_metadata: Vec<String>,
    pub classes: BTreeMap<String, Class>,
}

/// Value shape a parameter accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParKind {
    Float,
    Int,
    Bool,
    Str,
    Menu,
    OpenMenu,
    Pulse,
    /// Operator reference, with the families and classes that it takes (`OP` = any).
    Ref(Vec<String>),
    Unknown,
}

fn bad<T>(m: impl Into<String>) -> Res<T> {
    err("E401", m)
}

impl Param {
    pub(crate) fn menu_is_observed(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| m.evidence == Evidence::Observed)
    }
}

impl Class {
    /// Whether a running TouchDesigner of this build told what it knows about the class. A custom operator is described in no other way.
    pub fn was_asked(&self) -> bool {
        self.observed.is_some() || self.is_custom()
    }

    /// From a plugin or a file of the project, and not from TouchDesigner itself.
    pub fn is_custom(&self) -> bool {
        self.file == "custom" || self.file == "tox"
    }
}

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Res<Catalog> {
        let c: Catalog = serde_json::from_slice(bytes).map_err(|e| Diagnostic::error("E401", format!("invalid catalog: {e}")))?;
        c.validate()?;
        Ok(c)
    }

    /// The catalog in a file, as `schema generate` or `schema learn --write` made it. It is whole, whatever lies beside it.
    pub fn load(path: &Path) -> Res<Catalog> {
        let b = std::fs::read(path).map_err(|e| Diagnostic::error("E401", format!("cannot read catalog {}: {e}", path.display())))?;
        Self::parse(&b).map_err(|mut d| {
            d.message = format!("{}: {}", path.display(), d.message);
            d
        })
    }

    /// Whether answers of a running TouchDesigner went into it. Each class that was asked for says so itself, so no other file is needed to know.
    pub fn is_enriched(&self) -> bool {
        self.classes.values().any(|k| k.observed.is_some())
    }

    /// Where the bare declarations lie, once there are answers on top of them. Without answers the catalog holds nothing else.
    pub fn declared_place(path: &Path) -> PathBuf {
        path.with_extension(&DECLARED_ENDING[1..])
    }

    /// Only the declarations: the source of a catalog with answers, and any other catalog itself.
    pub fn load_declared(path: &Path) -> Res<Catalog> {
        let declared = Self::declared_place(path);
        if declared.is_file() && Answers::place(path).is_file() {
            return Self::load(&declared);
        }
        let c = Self::load(path)?;
        if c.is_enriched() { Err(Self::without_sources(path)) } else { Ok(c) }
    }

    /// A catalog that holds answers, and not all files that it was made from are there. It works, but whoever makes it again would lose something.
    pub(crate) fn without_sources(path: &Path) -> Box<Diagnostic> {
        let (declared, told) = (Self::declared_place(path), Answers::place(path));
        let lost: Vec<String> = [&declared, &told].into_iter().filter(|p| !p.is_file()).map(|p| p.display().to_string()).collect();
        let m = format!("{} holds answers of TouchDesigner, and what it was made from is missing: {}", path.display(), lost.join(", "));
        let repair = if told.is_file() {
            "`tdl schema generate --install DIR` makes the declarations again and keeps the answers"
        } else {
            "copy the missing files from where this catalog comes from, such as version control. To give the answers up, delete the catalog and make it with `tdl schema generate --install DIR`"
        };
        Diagnostic::error("E401", m).fix(repair, None)
    }

    pub(crate) fn validate(&self) -> Res<()> {
        if self.format != CATALOG_FORMAT {
            let m = format!("unsupported catalog format `{}`, this version reads `{CATALOG_FORMAT}`", self.format);
            return Err(Diagnostic::error("E401", m).fix("delete the catalog and make it with `tdl schema generate --install DIR`", None));
        }
        if self.classes.is_empty() {
            return bad("catalog has no classes");
        }
        for (name, c) in &self.classes {
            if !name.ends_with(&c.family) || c.family.is_empty() {
                return bad(format!("class {name} does not belong to family `{}`", c.family));
            }
            for (p, x) in &c.params {
                let Some(m) = x.menu.as_ref().filter(|m| m.closed) else { continue };
                if !m.evidence.certain() {
                    return bad(format!("{name}.{p}: a hint cannot close a menu"));
                }
                if self.kind(x) == ParKind::OpenMenu {
                    return bad(format!("{name}.{p}: a text with a menu takes every text, so its menu cannot be closed"));
                }
            }
            for (g, members) in &c.groups {
                if let Some(m) = members.iter().find(|m| !c.params.contains_key(m)) {
                    return bad(format!("{name} group {g} names missing parameter {m}"));
                }
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> String {
        by_class(self, &self.classes)
    }

    /// Digest of the canonical form without the texts that only explain a menu. Written class by class, because every command that compiles
    /// needs it.
    pub fn fingerprint(&self) -> String {
        let Catalog { format, build, platform, provenance, types, unknown_metadata, classes } = self;
        let facts = |c: &Class| {
            let mut v = json!(c);
            v.get_mut("observed").and_then(Value::as_object_mut).map(|o| o.remove("left_out"));
            for p in v["params"].as_object_mut().into_iter().flat_map(|p| p.values_mut()) {
                without_texts(p);
                // Lists of custom operators had labels before other classes could have some, and their projects are locked.
                if let Some(p) = p.as_object_mut().filter(|_| !c.is_custom()) {
                    p.remove("label");
                }
            }
            canonical(&v)
        };
        let classes = classes.iter().map(|(k, c)| (k.as_str(), facts(c)));
        let members = [
            ("format", canonical(&json!(format))),
            ("build", canonical(&json!(build))),
            ("platform", canonical(&json!(platform))),
            ("provenance", canonical(&json!(provenance))),
            ("types", canonical(&json!(types))),
            ("unknown_metadata", canonical(&json!(unknown_metadata))),
            ("classes", canonical_object(classes)),
        ];
        sha256_hex(canonical_object(members).as_bytes())
    }

    pub fn target(&self) -> String {
        format!("{} {}", self.build, self.platform)
    }

    /// Name of the catalog: build and platform.
    pub fn key(&self) -> String {
        format!("{}-{}", self.build, self.platform.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "-"))
    }

    /// Value shape as declared. For a reference `Target::kind` also knows the reviewed corrections.
    pub fn kind(&self, p: &Param) -> ParKind {
        self.kind_of(&p.ty)
    }

    pub(crate) fn kind_of(&self, ty: &str) -> ParKind {
        match ty {
            "ParMenu" => return ParKind::Menu,
            "ParStrMenu" => return ParKind::OpenMenu,
            "ParPulse" | "ParMomentary" => return ParKind::Pulse,
            _ => {}
        }
        match self.types.get(ty).and_then(|t| t.strip_prefix("Par['")?.strip_suffix("']")) {
            Some("float") => ParKind::Float,
            Some("int") => ParKind::Int,
            Some("bool") => ParKind::Bool,
            Some("str") => ParKind::Str,
            Some(r) => r.strip_prefix("None | ").map_or(ParKind::Unknown, |r| ParKind::Ref(vec![r.into()])),
            None => ParKind::Unknown,
        }
    }

    /// Value shape that the help names where the declaration tells none. Enough to stay silent about a value that fits, never to refuse one.
    pub fn likely(&self, p: &Param) -> Option<ParKind> {
        let told = self.kind_of(&format!("Par{}", p.help_style.as_ref()?));
        (self.kind(p) == ParKind::Unknown && told != ParKind::Unknown).then_some(told)
    }

    /// Declared restriction of a reference parameter, `None` for other parameters.
    pub fn reference(&self, p: &Param) -> Option<&str> {
        self.types.get(&p.ty)?.strip_prefix("Par['None | ")?.strip_suffix("']")
    }

    /// Whether the catalog has operators of this family. A new version of the host may bring one.
    pub fn has_family(&self, name: &str) -> bool {
        self.classes.values().any(|c| c.family == name)
    }

    /// Whether `class` is `wanted` or inherits from it (`OP` accepts everything).
    pub fn is_a(&self, class: &str, wanted: &str) -> bool {
        if wanted == "OP" {
            return true;
        }
        let Some(family) = self.classes.values().map(|x| x.family.as_str()).find(|f| class.ends_with(f)) else { return false };
        let mut c = class.to_string();
        for _ in 0..16 {
            if c == wanted {
                return true;
            }
            match self.classes.get(&c) {
                Some(x) => c = x.parent.clone(),
                // Abstract bases are not in the catalog. They derive from the family they end with.
                None if c != family && c.ends_with(family) => c = family.into(),
                None => return false,
            }
        }
        false
    }

    pub fn counts(&self) -> Value {
        let params = || self.classes.values().flat_map(|c| c.params.values());
        json!({
            "classes": self.classes.len(),
            "fields": params().count(),
            "ParMenu": params().filter(|p| p.ty == "ParMenu").count(),
            "ParMenuWithHint": params().filter(|p| p.ty == "ParMenu" && p.menu.is_some()).count(),
            "default_hints": params().filter(|p| p.default.is_some()).count(),
            "range_hints": params().filter(|p| p.range.is_some()).count(),
        })
    }
}

/// Closest known name by edit distance, for suggestions.
pub fn nearest<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<String> {
    let dist = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.chars().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let cur = row[j + 1];
                row[j + 1] = (prev + usize::from(x != *y)).min(row[j] + 1).min(cur + 1);
                prev = cur;
            }
        }
        row[b.len()]
    };
    known.map(|k| (dist(name, k), k)).min().filter(|(d, _)| *d <= 1 + name.len() / 3).map(|(_, k)| k.to_string())
}

/// Data of a target. Readable through `Target`, which never hands out a mutable reference.
#[derive(Clone, Debug)]
pub struct TargetData {
    pub catalog: Catalog,
    pub adapters: Adapters,
}

/// Catalog and matching adapters: everything the compiler knows about the target.
///
/// A target cannot be edited, because every build and plan compares its fingerprint:
///
/// ```compile_fail
/// fn edit(t: &mut tdc_schema::schema::Target) {
///     t.catalog.build = "other".into();
/// }
/// ```
///
/// Take it apart and build a new one instead. The new one is checked again:
///
/// ```
/// fn edit(t: tdc_schema::schema::Target) -> tdc_syntax::diag::Res<tdc_schema::schema::Target> {
///     let (mut catalog, adapters) = t.into_parts();
///     catalog.platform = "other".into();
///     tdc_schema::schema::Target::new(catalog, adapters)
/// }
/// ```
#[derive(Clone, Debug)]
pub struct Target {
    data: TargetData,
    digest: OnceLock<String>,
    ports: Ports,
    /// Who told the ports, if that was another build or platform.
    asked: Option<String>,
    contracts: Resolved,
    tox: BTreeMap<String, crate::custom::Sourced>,
    /// Files with the texts, the one of this catalog first, and what was found. They are read when somebody asks for the first text.
    help: Vec<PathBuf>,
    texts: OnceLock<Texts>,
}

/// Smallest and largest number of inputs per class, as a running host states them. Not part of the fingerprint: it only finds mistakes earlier
/// that the host would refuse anyway.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ports {
    pub format: String,
    pub build: String,
    /// Platform that was asked. Without it the numbers count as those of another platform.
    #[serde(default)]
    pub platform: Option<String>,
    pub evidence: String,
    pub classes: BTreeMap<String, [u32; 2]>,
}

/// How many wires an operator takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Takes<'a> {
    pub least: usize,
    pub most: usize,
    pub evidence: &'a str,
    /// Build and platform that were asked, where they are not those of the catalog. Then the numbers refuse nothing.
    pub elsewhere: Option<&'a str>,
}

impl Ports {
    pub const FORMAT: &str = "tdl.ports/1";
    pub fn parse(text: &str) -> Res<Ports> {
        let p: Ports = serde_json::from_str(text).map_err(|e| Diagnostic::error("E401", format!("invalid list of inputs: {e}")))?;
        if p.format != Self::FORMAT {
            return Err(Diagnostic::error("E401", format!("unsupported format `{}` of the list of inputs", p.format)));
        }
        Ok(p)
    }
}

impl std::ops::Deref for Target {
    type Target = TargetData;
    fn deref(&self) -> &TargetData {
        &self.data
    }
}

impl Target {
    pub fn new(catalog: Catalog, adapters: Adapters) -> Res<Target> {
        let adapters = adapters.loosened(&catalog.build);
        Self::joined(catalog, adapters)
    }
    /// Like `new`, for adapters of which every contract fits the build already.
    pub(crate) fn joined(catalog: Catalog, adapters: Adapters) -> Res<Target> {
        adapters.check_against(&catalog)?;
        Ok(Target {
            data: TargetData { catalog, adapters },
            digest: Default::default(),
            ports: Ports::default(),
            asked: None,
            contracts: Resolved::default(),
            tox: BTreeMap::new(),
            help: vec![],
            texts: OnceLock::new(),
        })
    }
    /// Takes the texts from the file of the catalog, or else from one of the others, once somebody asks for one.
    pub fn with_texts(self, help: Vec<PathBuf>) -> Target {
        Target { help, texts: OnceLock::new(), ..self }
    }
    pub(crate) fn help(&self) -> Vec<PathBuf> {
        self.help.clone()
    }
    pub fn texts(&self) -> &Texts {
        self.texts.get_or_init(|| Texts::load(&self.help, &self.data.catalog))
    }
    /// Class and name under which the help describes a parameter: a later block of a sequence is like the first one, and a component from a
    /// file has the parameters of its class.
    fn page_of<'a>(&'a self, class: &'a str, name: &str) -> (&'a str, String) {
        let block = self.catalog.classes.get(class).and_then(|k| k.params.block(name));
        (self.host_class(class), block.map_or_else(|| name.to_string(), |b| b.first))
    }
    /// What is known about a parameter in words.
    pub fn told(&self, class: &str, name: &str) -> Told<'_> {
        let own = self.catalog.classes.get(class).and_then(|k| k.params.get(name)?.label.as_deref());
        let (class, first) = self.page_of(class, name);
        let t = self.texts().param(class, &first);
        Told { label: own.unwrap_or(t.label), ..t }
    }
    /// What the help says about an item of a menu.
    pub fn told_item(&self, class: &str, name: &str, value: &str) -> &str {
        let (class, first) = self.page_of(class, name);
        self.texts().item(class, &first, value)
    }
    /// The one parameter with this label, whatever its signs and capitals. A label that several share names none of them.
    pub fn labelled(&self, class: &str, label: &str) -> Option<&str> {
        let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let wanted = plain(label);
        let k = self.catalog.classes.get(class).filter(|_| !wanted.is_empty())?;
        let mut all = k.params.keys().filter(|p| plain(self.told(class, p).label) == wanted);
        all.next().filter(|_| all.next().is_none()).map(String::as_str)
    }
    /// The parameter that somebody probably meant: the one whose label they wrote, or else the one with the most similar name.
    pub fn meant(&self, class: &str, written: &str) -> Option<String> {
        let names = || self.catalog.classes.get(class).into_iter().flat_map(|k| k.params.keys()).map(String::as_str);
        self.called(class, written).or_else(|| self.labelled(class, written)).map(String::from).or_else(|| nearest(written, names()))
    }
    /// The question whether somebody meant this parameter, with what it does.
    pub fn proposal(&self, class: &str, name: &str) -> String {
        let t = self.told(class, name);
        let gap = if t.label.is_empty() || t.about.is_empty() { "" } else { ": " };
        let what = format!("{}{gap}{}", t.label, t.about);
        format!("did you mean `:{name}`?{}{what}", if what.is_empty() { "" } else { " " })
    }
    pub(crate) fn with_tox(self, tox: BTreeMap<String, crate::custom::Sourced>) -> Target {
        Target { tox, ..self }
    }
    pub(crate) fn sources(&self) -> &BTreeMap<String, crate::custom::Sourced> {
        &self.tox
    }
    pub(crate) fn ports(&self) -> &Ports {
        &self.ports
    }
    pub(crate) fn sourced(&self, class: &str) -> Option<&crate::custom::Sourced> {
        self.tox.get(class)
    }
    /// The file that components of this class come from.
    pub fn tox(&self, class: &str) -> Option<&crate::custom::Tox> {
        self.tox.get(class).map(|x| &x.tox)
    }
    /// The class that TouchDesigner knows.
    pub fn host_class<'a>(&'a self, class: &'a str) -> &'a str {
        self.tox(class).map_or(class, |x| &x.class)
    }
    /// Family of what an operator gives at an output. What stands in a component decides about its connectors, so only one from a file has known
    /// ones.
    pub fn outlet(&self, class: &str, out: usize) -> Option<&str> {
        match self.tox(class) {
            Some(x) => x.outputs.get(out).map(String::as_str).filter(|f| !f.is_empty()),
            None => self.catalog.classes.get(class).map(|c| c.family.as_str()).filter(|f| *f != "COMP"),
        }
    }
    /// Family that an input of a component from a file takes.
    pub fn inlet(&self, class: &str, slot: usize) -> Option<&str> {
        self.tox(class)?.inputs.get(slot).map(String::as_str).filter(|f| !f.is_empty())
    }
    pub fn with_ports(self, ports: Ports) -> Target {
        let c = &self.catalog;
        let asked = (ports.build != c.build || ports.platform.as_ref() != Some(&c.platform))
            .then(|| format!("{} {}", ports.build, ports.platform.as_deref().unwrap_or("on an unknown platform")));
        Target { ports, asked, ..self }
    }
    pub(crate) fn resolved(self, contracts: Resolved) -> Target {
        Target { contracts, ..self }
    }
    pub(crate) fn contracts(&self) -> &Resolved {
        &self.contracts
    }
    /// Smallest and largest number of wires that the host takes, and who says so.
    pub fn takes(&self, class: &str) -> Option<Takes<'_>> {
        let told = self.catalog.classes.get(class).and_then(|k| k.observed.as_ref());
        // The reviewed list counts first where it is for this build.
        let listed = self.asked.is_none() && self.ports.classes.contains_key(class);
        if let Some((o, [least, most])) = told.filter(|_| !listed).and_then(|o| Some((o, o.inputs?.map(|n| n as usize)))) {
            return Some(Takes { least, most, evidence: &o.source, elsewhere: None });
        }
        let [least, most] = self.ports.classes.get(class)?.map(|n| n as usize);
        Some(Takes { least, most, evidence: &self.ports.evidence, elsewhere: self.asked.as_deref() })
    }
    /// How many outputs an operator has: as reviewed, or else as a running TouchDesigner of this build told.
    pub fn outputs(&self, class: &str) -> Option<u32> {
        let own = self.adapters.classes.get(class).map(|k| k.outputs).filter(|n| *n != Contract::ANY_OUTPUTS);
        own.map(u32::from).or_else(|| self.catalog.classes.get(class)?.observed.as_ref()?.outputs)
    }
    /// The same target with another state of its catalog.
    pub fn with_catalog(self, catalog: Catalog) -> Target {
        Target { data: TargetData { catalog, ..self.data }, digest: OnceLock::new(), ..self }
    }
    /// Facts that come from another build than this one. They are used with care, and every report names them.
    pub fn gaps(&self) -> Vec<String> {
        let build = &self.catalog.build;
        let rules = (!self.adapters.reviewed(build)).then(|| {
            let from = self.adapters.builds.join(", ");
            format!(
                "the rules of adapter {} were reviewed for {from}, not for {build}; they refuse and simplify nothing",
                self.adapters.name
            )
        });
        rules.into_iter().chain(self.contracts.unreviewed(build)).collect()
    }
    pub fn load(catalog: &Path, adapters: &Path) -> Res<Target> {
        Self::new(Catalog::load(catalog)?, Adapters::load(adapters)?)
    }
    pub fn into_parts(self) -> (Catalog, Adapters) {
        (self.data.catalog, self.data.adapters)
    }
    pub fn fingerprint(&self) -> String {
        self.digest.get_or_init(|| digest(&json!([self.catalog.fingerprint(), self.adapters]))).clone()
    }
}
