//! Versioned operator catalogs and adapter contracts, both loaded as data.
mod adapters;
mod diff;
mod import;

pub use adapters::{ADAPTER_FORMAT, Adapters, Capability, Contract, UniformBinding};
pub use diff::diff;

use crate::canon::{canonical, canonical_object, digest, sha256_hex};
use crate::resolve::Resolved;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const CATALOG_FORMAT: &str = "tdl.catalog/1";

/// How strongly a property is known. Only `VerifiedContract` may reject a program.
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    pub values: Vec<String>,
    /// A closed menu rejects other values; an open one only warns.
    pub closed: bool,
    pub evidence: Evidence,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    pub conflicts: Vec<String>,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Res<Catalog> {
        let c: Catalog = serde_json::from_slice(bytes).map_err(|e| Diagnostic::error("E401", format!("invalid catalog: {e}")))?;
        c.validate()?;
        Ok(c)
    }

    pub fn load(path: &Path) -> Res<Catalog> {
        let b = std::fs::read(path).map_err(|e| Diagnostic::error("E401", format!("cannot read catalog {}: {e}", path.display())))?;
        Self::parse(&b)
    }

    fn validate(&self) -> Res<()> {
        if self.format != CATALOG_FORMAT {
            return bad(format!("unsupported catalog format `{}`", self.format));
        }
        if self.classes.is_empty() {
            return bad("catalog has no classes");
        }
        for (name, c) in &self.classes {
            if !name.ends_with(&c.family) || c.family.is_empty() {
                return bad(format!("class {name} does not belong to family `{}`", c.family));
            }
            for (p, x) in &c.params {
                if let Some(m) = &x.menu
                    && m.closed
                    && m.evidence < Evidence::Declared
                {
                    return bad(format!("{name}.{p}: a hint cannot close a menu"));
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
        serde_json::to_string(self).expect("catalog serializes") + "\n"
    }

    /// Digest of the canonical form. Written class by class, because every command that compiles needs it.
    pub fn fingerprint(&self) -> String {
        let Catalog { format, build, platform, provenance, types, unknown_metadata, classes } = self;
        let classes = classes.iter().map(|(k, c)| (k.as_str(), canonical(&json!(c))));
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
        match p.ty.as_str() {
            "ParMenu" => return ParKind::Menu,
            "ParStrMenu" => return ParKind::OpenMenu,
            "ParPulse" | "ParMomentary" => return ParKind::Pulse,
            _ => {}
        }
        let base = self.types.get(&p.ty).and_then(|t| t.strip_prefix("Par['")).and_then(|t| t.strip_suffix("']"));
        match base {
            Some("float") => ParKind::Float,
            Some("int") => ParKind::Int,
            Some("bool") => ParKind::Bool,
            Some("str") => ParKind::Str,
            _ => self.reference(p).map_or(ParKind::Unknown, |r| ParKind::Ref(vec![r.into()])),
        }
    }

    /// Declared restriction of a reference parameter, `None` for other parameters.
    pub fn reference(&self, p: &Param) -> Option<&str> {
        self.types.get(&p.ty)?.strip_prefix("Par['None | ")?.strip_suffix("']")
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
    digest: std::sync::OnceLock<String>,
    ports: Ports,
    contracts: Resolved,
    tox: BTreeMap<String, crate::custom::Sourced>,
}

/// Smallest and largest number of inputs per class, as a running host states them. Not part of the fingerprint: it only finds mistakes earlier
/// that the host would refuse anyway.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ports {
    pub format: String,
    pub build: String,
    pub evidence: String,
    pub classes: BTreeMap<String, [u32; 2]>,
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
        adapters.check_against(&catalog)?;
        Ok(Target {
            data: TargetData { catalog, adapters },
            digest: Default::default(),
            ports: Ports::default(),
            contracts: Resolved::default(),
            tox: BTreeMap::new(),
        })
    }
    pub(crate) fn with_tox(self, tox: BTreeMap<String, crate::custom::Sourced>) -> Target {
        Target { tox, ..self }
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
    /// Family of what an operator gives at an output. Only a component from a file has connectors of other families than its own.
    pub fn outlet(&self, class: &str, out: usize) -> Option<&str> {
        match self.tox(class) {
            Some(x) => x.outputs.get(out).map(String::as_str).filter(|f| !f.is_empty()),
            None => self.catalog.classes.get(class).map(|c| c.family.as_str()),
        }
    }
    /// Family that an input of a component from a file takes.
    pub fn inlet(&self, class: &str, slot: usize) -> Option<&str> {
        self.tox(class)?.inputs.get(slot).map(String::as_str).filter(|f| !f.is_empty())
    }
    pub fn with_ports(self, ports: Ports) -> Target {
        Target { ports, ..self }
    }
    pub(crate) fn resolved(self, contracts: Resolved) -> Target {
        Target { contracts, ..self }
    }
    pub(crate) fn contracts(&self) -> &Resolved {
        &self.contracts
    }
    /// Smallest and largest number of wires that the host takes, and who says so.
    pub fn takes(&self, class: &str) -> Option<(usize, usize, &str)> {
        self.ports.classes.get(class).map(|p| (p[0] as usize, p[1] as usize, self.ports.evidence.as_str()))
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
