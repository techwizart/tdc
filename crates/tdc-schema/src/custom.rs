//! Operator classes that a running TouchDesigner described, such as plugins. They extend the catalog of one project.
use crate::schema::{Capability, Catalog, Class, Contract, Evidence, Fact, Menu, Param, Target};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

pub const FORMAT: &str = "tdl.custom/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub format: String,
    /// Build that described the classes.
    pub build: String,
    pub classes: BTreeMap<String, Learned>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Learned {
    pub label: String,
    pub family: String,
    pub custom: bool,
    pub min_inputs: u32,
    pub max_inputs: u32,
    pub outputs: u32,
    pub params: BTreeMap<String, Told>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Told {
    #[serde(rename = "type")]
    pub ty: String,
    pub label: String,
    pub page: String,
    pub style: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub default: Value,
    /// Lowest and highest value that the parameter accepts, `null` where it has no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[Value; 2]>,
}

impl Custom {
    pub fn parse(text: &str) -> Res<Custom> {
        let c: Custom =
            serde_json::from_str(text).map_err(|e| Diagnostic::error("E401", format!("invalid list of custom operators: {e}")))?;
        if c.format != FORMAT {
            return Err(Diagnostic::error("E401", format!("unsupported format `{}` of custom operators", c.format)));
        }
        Ok(c)
    }

    /// The target with these classes. A class of the catalog keeps its entry.
    pub fn extend(&self, t: Target) -> Res<Target> {
        let (mut catalog, mut adapters) = t.into_parts();
        if self.build != catalog.build {
            let m = format!("the custom operators were learned from build {}, the catalog describes {}", self.build, catalog.build);
            return Err(Diagnostic::error("E401", m).fix("run `tdl schema learn` again", None));
        }
        let source = format!("TouchDesigner {}", self.build);
        for (name, k) in &self.classes {
            if !name.ends_with(&k.family) || k.family.is_empty() {
                return Err(Diagnostic::error("E401", format!("custom operator {name} does not belong to family `{}`", k.family)));
            }
            if catalog.classes.contains_key(name) {
                continue;
            }
            if let Some(p) = k.params.values().find(|p| !known(&catalog, &p.ty)) {
                return Err(Diagnostic::error("E401", format!("custom operator {name} has a parameter of unknown type {}", p.ty)));
            }
            catalog.classes.insert(name.clone(), k.class(&source));
            let small = |n: u32| u8::try_from(n).ok();
            let contract = Contract {
                capability: Capability::StructuralRules,
                evidence: source.clone(),
                min_inputs: small(k.min_inputs).unwrap_or(0),
                max_inputs: small(k.max_inputs),
                input_family: None,
                outputs: small(k.outputs).unwrap_or(1),
                effects: vec![],
                // Nothing tells whether a plugin remembers something, so a change of it needs an approval like that of any unknown operator.
                stateful: true,
                delayed_params: vec![],
                units: BTreeMap::new(),
                state_safe_params: vec![],
                model: None,
            };
            adapters.classes.entry(name.clone()).or_insert(contract);
        }
        Target::new(catalog, adapters)
    }
}

fn known(c: &Catalog, ty: &str) -> bool {
    c.types.contains_key(ty)
}

impl Learned {
    fn class(&self, source: &str) -> Class {
        let fact =
            |v: &Value| Some(Fact { value: v.clone(), evidence: Evidence::Observed, source: source.into() }).filter(|f| !f.value.is_null());
        let param = |p: &Told| Param {
            ty: p.ty.clone(),
            page: p.page.clone(),
            label: Some(p.label.clone()),
            style: Some(p.style.clone()),
            help_style: None,
            group: None,
            // A plugin may change its menus while it runs, so an unknown word is only a warning.
            menu: p.menu.as_ref().map(|m| Menu { values: m.clone(), closed: false, evidence: Evidence::Observed, source: source.into() }),
            default: fact(&p.default),
            range: p.range.as_ref().filter(|r| r.iter().any(|x| !x.is_null())).and_then(|r| fact(&serde_json::json!(r))),
            unit: None,
            conflicts: vec![],
        };
        Class {
            family: self.family.clone(),
            parent: self.family.clone(),
            file: "custom".into(),
            doc: None,
            input_indices_hint: vec![],
            max_inputs_hint: Some(self.max_inputs),
            params: self.params.iter().map(|(k, p)| (k.clone(), param(p))).collect(),
            groups: BTreeMap::new(),
        }
    }
}
