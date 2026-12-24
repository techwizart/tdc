//! Versioned operator catalogs and adapter contracts, both loaded as data.
use crate::canon::{digest, sha256_hex};
use crate::resolve::Resolved;
use crate::rules::{CodeRules, ForeignKind, Model, Rule};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const CATALOG_FORMAT: &str = "tdl.catalog/1";
pub const ADAPTER_FORMAT: &str = "tdl.adapters/2";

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

fn opt_str(v: &Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().map(str::to_string)
}

impl Catalog {
    /// Normalizes the extractor output (`reference/schema.json` layout).
    pub fn import(raw: &[u8]) -> Res<Catalog> {
        let v: Value = serde_json::from_slice(raw).map_err(|e| Diagnostic::error("E401", format!("extractor output is not JSON: {e}")))?;
        let build = v["build"].as_str().unwrap_or("");
        let Some((build, platform)) = build.split_once(' ') else {
            return bad("extractor output has no `build platform` string");
        };
        let Some(ops) = v["operators"].as_object() else { return bad("extractor output has no operators") };
        let types: BTreeMap<String, String> =
            v["types"].as_object().into_iter().flatten().filter_map(|(k, t)| Some((k.clone(), t.as_str()?.to_string()))).collect();
        let mut classes = BTreeMap::new();
        for (name, op) in ops {
            let mut groups = BTreeMap::new();
            let mut group_of = BTreeMap::new();
            for (g, x) in op["groups"].as_object().into_iter().flatten() {
                let members: Vec<String> =
                    x["members"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(str::to_string)).collect();
                for m in &members {
                    group_of.insert(m.clone(), g.clone());
                }
                if members.len() > 1 {
                    groups.insert(g.clone(), members);
                }
            }
            let mut params = Params::default();
            let Some(raw_params) = op["params"].as_object() else { return bad(format!("class {name} has no parameter table")) };
            for (p, x) in raw_params {
                let Some(ty) = opt_str(x, "type") else { return bad(format!("{name}.{p} has no type")) };
                let style = opt_str(x, "style");
                let help_style = opt_str(x, "help_style");
                let mut conflicts = vec![];
                if let (Some(a), Some(b)) = (&style, &help_style)
                    && a != b
                {
                    conflicts.push(format!("declared style {a}, parameter help says {b}"));
                }
                if x.get("group_collision").is_some() {
                    conflicts.push("menu list in help mixes parameter names; not imported".into());
                }
                if x.get("menu_ambiguous").is_some() {
                    conflicts.push("help lists several different menus; not imported".into());
                }
                let hint = |k: &str| {
                    x.get(k).map(|h| Fact {
                        value: h["value"].clone(),
                        evidence: Evidence::Hint,
                        source: opt_str(h, "source").unwrap_or_else(|| h["sources"].to_string()),
                    })
                };
                params.insert(
                    p.clone(),
                    Param {
                        page: opt_str(x, "page").unwrap_or_default(),
                        label: None,
                        style,
                        help_style,
                        group: group_of.get(p).filter(|g| *g != p).cloned(),
                        menu: x.get("menu_hint").map(|m| Menu {
                            values: m["values"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect(),
                            closed: false,
                            evidence: Evidence::Hint,
                            source: opt_str(m, "source").unwrap_or_default(),
                        }),
                        default: hint("default_hint"),
                        range: hint("range_hint"),
                        unit: None,
                        conflicts,
                        ty,
                    },
                );
            }
            let docs = &op["docs"];
            classes.insert(
                name.clone(),
                Class {
                    family: opt_str(op, "family").unwrap_or_default(),
                    parent: opt_str(op, "parent").unwrap_or_default(),
                    file: opt_str(op, "file").unwrap_or_default(),
                    doc: opt_str(docs, "title"),
                    input_indices_hint: docs["input_indices"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|i| i.as_u64().map(|i| i as u32))
                        .collect(),
                    max_inputs_hint: docs["max_inputs_hint"].as_u64().map(|i| i as u32),
                    params,
                    groups,
                },
            );
        }
        let c = Catalog {
            format: CATALOG_FORMAT.into(),
            build: build.into(),
            platform: platform.into(),
            provenance: BTreeMap::from([
                ("extractor_output_sha256".into(), sha256_hex(raw)),
                ("declared_fields".into(), "tdi static AST".into()),
                ("help".into(), "Config/TDParameterHelp.json and OfflineHelp pages; hints only".into()),
            ]),
            types,
            unknown_metadata: ["parameter_defaults", "numeric_limits", "enum_items", "port_constraints", "availability", "cook_semantics"]
                .map(String::from)
                .to_vec(),
            classes,
        };
        c.validate()?;
        Ok(c)
    }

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

    pub fn fingerprint(&self) -> String {
        digest(&serde_json::to_value(self).expect("catalog serializes"))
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

/// Machine-readable catalog comparison. Unknown and known defaults are different states.
pub fn diff(a: &Catalog, b: &Catalog) -> Value {
    let keys = |x: BTreeSet<&String>, y: BTreeSet<&String>| -> (Vec<String>, Vec<String>) {
        (y.difference(&x).map(|s| s.to_string()).collect(), x.difference(&y).map(|s| s.to_string()).collect())
    };
    let (added, removed) = keys(a.classes.keys().collect(), b.classes.keys().collect());
    let mut changed = vec![];
    for (name, x) in &a.classes {
        let Some(y) = b.classes.get(name) else { continue };
        let (more, fewer) = keys(x.params.keys().collect(), y.params.keys().collect());
        changed.extend(more.iter().map(|p| json!({"class": name, "param": p, "change": "added"})));
        changed.extend(fewer.iter().map(|p| json!({"class": name, "param": p, "change": "removed"})));
        if (&x.family, &x.parent) != (&y.family, &y.parent) {
            changed.push(json!({"class": name, "change": "lineage", "before": [x.family, x.parent], "after": [y.family, y.parent]}));
        }
        for g in x.groups.keys().chain(y.groups.keys().filter(|g| !x.groups.contains_key(*g))) {
            let (u, v) = (x.groups.get(g), y.groups.get(g));
            if u != v {
                changed.push(json!({"class": name, "group": g, "change": "members", "before": u, "after": v}));
            }
        }
        for (p, q) in x.params.iter().filter_map(|(p, u)| Some((p, (u, y.params.get(p)?)))) {
            let (u, v) = (serde_json::to_value(q.0).expect("param"), serde_json::to_value(q.1).expect("param"));
            for f in ["type", "style", "menu", "default", "range", "unit", "group"] {
                if u.get(f) != v.get(f) {
                    let show = |x: Option<&Value>| x.cloned().unwrap_or_else(|| json!("unknown"));
                    changed.push(json!({"class": name, "param": p, "change": f, "before": show(u.get(f)), "after": show(v.get(f))}));
                }
            }
        }
    }
    let types: Vec<Value> = a
        .types
        .keys()
        .chain(b.types.keys().filter(|k| !a.types.contains_key(*k)))
        .filter(|k| a.types.get(*k) != b.types.get(*k))
        .map(|k| json!({"type": k, "before": a.types.get(k), "after": b.types.get(k)}))
        .collect();
    let target_changed = a.target() != b.target();
    // Additions cannot invalidate an existing program. Everything else can, also under an unchanged version.
    let breaking = !removed.is_empty()
        || types.iter().any(|t| !t["before"].is_null())
        || changed.iter().any(|c| c["change"] != "added" && !(c["change"] == "members" && c["before"].is_null()));
    json!({
        "from": {"target": a.target(), "fingerprint": a.fingerprint()},
        "to": {"target": b.target(), "fingerprint": b.fingerprint()},
        "added_classes": added, "removed_classes": removed, "changes": changed, "type_changes": types,
        "target_changed": target_changed,
        "catalog_changed": a.fingerprint() != b.fingerprint(),
        "compatibility_review_required": target_changed || breaking,
        // Earlier name of the previous field.
        "migration_required": target_changed || breaking,
    })
}

/// What is known about a class beyond its declared fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    KnownSchema,
    StructuralRules,
    ModeledSemantics,
}

/// Structural and semantic contract for one class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub capability: Capability,
    pub evidence: String,
    pub min_inputs: u8,
    /// `null` = variadic.
    pub max_inputs: Option<u8>,
    pub input_family: Option<String>,
    pub outputs: u8,
    #[serde(default)]
    pub effects: Vec<String>,
    #[serde(default)]
    pub stateful: bool,
    /// Reference parameters that read the previous frame rather than the current one.
    #[serde(default)]
    pub delayed_params: Vec<String>,
    /// Units confirmed for a parameter in this profile.
    #[serde(default)]
    pub units: BTreeMap<String, String>,
    /// Parameter changes that keep operator memory.
    #[serde(default)]
    pub state_safe_params: Vec<String>,
    /// Reference model for the simulator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Adapters {
    pub format: String,
    pub name: String,
    pub builds: Vec<String>,
    pub live_status: String,
    pub classes: BTreeMap<String, Contract>,
    /// Parameters permitted by the restricted first-slice profile (§1.1), per class.
    pub slice_fields: BTreeMap<String, Vec<String>>,
    /// Uniform binding layouts confirmed for shader operators.
    #[serde(default)]
    pub uniform_bindings: BTreeMap<String, UniformBinding>,
    /// Operation to operator. An operation without a rule has no native lowering.
    pub lowering: BTreeMap<String, Rule>,
    /// Operator that brings a patch input into the network, per family.
    pub inputs: BTreeMap<String, Rule>,
    pub foreign: BTreeMap<String, ForeignKind>,
    pub code: CodeRules,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UniformBinding {
    pub name_param: String,
    pub value_params: Vec<String>,
    pub max: u32,
    pub evidence: String,
}

impl Adapters {
    pub fn parse(bytes: &[u8]) -> Res<Adapters> {
        let a: Adapters = serde_json::from_slice(bytes).map_err(|e| Diagnostic::error("E401", format!("invalid adapter file: {e}")))?;
        if a.format != ADAPTER_FORMAT {
            return bad(format!("unsupported adapter format `{}`", a.format));
        }
        Ok(a)
    }

    pub fn load(path: &Path) -> Res<Adapters> {
        let b = std::fs::read(path).map_err(|e| Diagnostic::error("E401", format!("cannot read adapters {}: {e}", path.display())))?;
        Self::parse(&b)
    }

    /// Adapter rules must name real classes and parameters of the catalog they are used with.
    pub fn check_against(&self, c: &Catalog) -> Res<()> {
        if !self.builds.contains(&c.build) {
            return Err(Diagnostic::error("E401", format!("adapter `{}` supports builds {:?}, catalog is {}", self.name, self.builds, c.build))
                .fix(
                    format!(
                        "compare the catalogs with `tdl schema diff`, review the rules of `{}`, then add {:?} to its `builds` or select another file with --adapters",
                        self.name, c.build
                    ),
                    None,
                ));
        }
        for (name, k) in &self.classes {
            let Some(cls) = c.classes.get(name) else { return bad(format!("adapter names unknown class {name}")) };
            for p in k.delayed_params.iter().chain(k.units.keys()).chain(&k.state_safe_params) {
                if !cls.params.contains_key(p) {
                    return bad(format!("adapter names unknown parameter {name}.{p}"));
                }
            }
        }
        for (name, fields) in &self.slice_fields {
            for f in fields {
                if c.classes.get(name).is_none_or(|x| !x.params.contains_key(f)) {
                    return bad(format!("slice profile names unknown field {name}.{f}"));
                }
            }
        }
        crate::rules::check(self, c).or_else(bad)
    }

    pub fn capability(&self, class: &str) -> Capability {
        self.classes.get(class).map_or(Capability::KnownSchema, |c| c.capability)
    }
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
