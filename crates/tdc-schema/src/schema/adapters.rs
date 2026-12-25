//! The adapter file: contracts of classes, and which operator implements an operation of the language.
use super::{Catalog, bad};
use crate::rules::{CodeRules, ForeignKind, Model, Rule};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use tdc_syntax::diag::{Diagnostic, Res};

pub const ADAPTER_FORMAT: &str = "tdl.adapters/2";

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
