//! The adapter file: contracts of classes, and which operator implements an operation of the language.
use super::{Catalog, bad};
use crate::rules::{CodeRules, Model, Rule};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tdc_syntax::diag::{Diagnostic, Res};

pub const ADAPTER_FORMAT: &str = "tdl.adapters/3";

/// What is known about a class beyond its declared fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    KnownSchema,
    StructuralRules,
    ModeledSemantics,
}

/// What `tdl` assumes about one class: its effects, its memory, and a model for the simulator and the optimizer. How many wires an operator takes and gives stands in the
/// catalog, because only TouchDesigner decides that. A contract never refuses a network that TouchDesigner takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub capability: Capability,
    pub evidence: String,
    /// Family of the wires that it takes. TouchDesigner joins no others.
    pub input_family: Option<String>,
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
    /// Builds whose declarations and help somebody compared with the rules.
    pub builds: Vec<String>,
    /// Builds that use the rules without such a comparison. There they only help to build a network: nothing is refused or simplified because of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumed: Vec<String>,
    pub live_status: String,
    pub classes: BTreeMap<String, Contract>,
    /// Operation to operator. An operation without a rule has no native lowering.
    pub lowering: BTreeMap<String, Rule>,
    /// Operator that brings a patch input into the network, per family.
    pub inputs: BTreeMap<String, Rule>,
    pub code: CodeRules,
}

impl Adapters {
    pub fn parse(bytes: &[u8]) -> Res<Adapters> {
        let invalid = |e: serde_json::Error| Diagnostic::error("E401", format!("invalid adapter file: {e}"));
        let v: Value = serde_json::from_slice(bytes).map_err(invalid)?;
        if v["format"] != ADAPTER_FORMAT {
            let m = format!("unsupported adapter format {}, this version reads \"{ADAPTER_FORMAT}\"", v["format"]);
            let fix = "take the file from the schemas of this version, or make it again with `tdl schema generate --install DIR`";
            return Err(Diagnostic::error("E401", m).fix(fix, None));
        }
        serde_json::from_value(v).map_err(|e| *invalid(e)).map_err(Box::new)
    }

    pub fn load(path: &Path) -> Res<Adapters> {
        let b = std::fs::read(path).map_err(|e| Diagnostic::error("E401", format!("cannot read adapters {}: {e}", path.display())))?;
        Self::parse(&b)
    }

    /// Adapter rules must name real classes and parameters of the catalog they are used with.
    pub fn check_against(&self, c: &Catalog) -> Res<()> {
        if !self.reviewed(&c.build) && !self.assumed.contains(&c.build) {
            return Err(Diagnostic::error("E401", format!("adapter `{}` supports builds {:?}, catalog is {}", self.name, self.builds, c.build))
                .fix(
                    format!(
                        "`tdl schema generate` writes rules for a new build, which count as assumed. After you compared the catalogs with `tdl schema diff` and reviewed the rules of `{}`, add {:?} to its `builds`. Or select another file with --adapters",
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
        crate::rules::check(self, c).or_else(bad)
    }

    pub fn reviewed(&self, build: &str) -> bool {
        self.builds.iter().any(|b| b == build)
    }

    /// The rules for a build that nobody compared with them, without those that name something the build lacks, and what those were.
    pub fn assumed_for(mut self, c: &Catalog) -> (Adapters, Vec<String>) {
        self.assumed = vec![c.build.clone()];
        let gone = crate::rules::fit(&mut self, c);
        (self, gone)
    }

    /// What is left of the rules for a build that nobody compared with them: which operator does what, but no semantics.
    pub(super) fn loosened(mut self, build: &str) -> Adapters {
        if self.reviewed(build) {
            return self;
        }
        let note = format!("; reviewed for {}, assumed for {build}", self.builds.join(", "));
        for c in self.classes.values_mut() {
            c.capability = c.capability.min(Capability::StructuralRules);
            (c.input_family, c.model) = (None, None);
            c.state_safe_params.clear();
            if !c.evidence.ends_with(&note) {
                c.evidence += &note;
            }
        }
        self
    }

    /// All rules without the words that explain them, and whether somebody reviewed them for this build.
    pub(super) fn facts(&self, build: &str) -> Value {
        let Adapters { classes, lowering, inputs, code, format: _, name: _, builds: _, assumed: _, live_status: _ } = self;
        let mut v = json!({"classes": classes, "lowering": lowering, "inputs": inputs, "code": {"": code}});
        let rows = v.as_object_mut().into_iter().flat_map(|m| m.values_mut()).filter_map(Value::as_object_mut).flat_map(|m| m.values_mut());
        rows.filter_map(Value::as_object_mut).for_each(|row| drop(row.remove("evidence")));
        json!([self.reviewed(build), v])
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("adapters serialize") + "\n"
    }

    pub fn capability(&self, class: &str) -> Capability {
        self.classes.get(class).map_or(Capability::KnownSchema, |c| c.capability)
    }
}
