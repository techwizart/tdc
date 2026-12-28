//! Operator classes that a running TouchDesigner described: plugins, and components from `.tox` files. They extend the catalog of one project.
use crate::resolve::{Contents, Keeps, Proof};
use crate::schema::{Capability, Catalog, Class, Contract, Evidence, Fact, Menu, Observed, Param, Target};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

pub const FORMAT: &str = "tdl.custom/2";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub format: String,
    /// Build that described the classes.
    pub build: String,
    pub classes: BTreeMap<String, Learned>,
    /// Components from files, by the name that a program uses.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, Tox>,
}

/// The public side of a component from a file. What is inside belongs to the file: nothing here describes it, and nobody reads or changes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tox {
    /// Relative to the project.
    pub path: String,
    /// Of the file whose interface this is.
    pub sha256: String,
    /// Build that described it.
    pub build: String,
    /// Class of the component in TouchDesigner.
    pub class: String,
    /// Families of its connectors, in order. Empty text where the host did not say.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// Its custom parameters. The others are those of `class`.
    pub interface: Learned,
}

/// What `Target` keeps about a component from a file.
#[derive(Clone, Debug)]
pub(crate) struct Sourced {
    pub tox: Tox,
    pub keeps: Keeps,
}

impl Tox {
    /// What a person approves before the file may run in TouchDesigner.
    pub fn approval(path: &str, sha256: &str) -> String {
        format!("load:{path}#{sha256}")
    }

    /// Text of the field that says which file an operator comes from.
    pub fn field(&self) -> String {
        serde_json::json!({"base": self.class, "path": self.path, "sha256": self.sha256}).to_string()
    }

    /// Path and hash from such a text.
    pub fn read(field: &str) -> Option<(String, String)> {
        let v: Value = serde_json::from_str(field).ok()?;
        Some((v["path"].as_str()?.into(), v["sha256"].as_str()?.into()))
    }
}

/// Name of the class for a file, such as `pulseCOMP` for `parts/pulse.tox`.
pub fn class_name(path: &str) -> String {
    let stem = path.rsplit('/').next().unwrap_or(path).rsplit_once('.').map_or(path, |x| x.0);
    let clean: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let lead = if clean.starts_with(|c: char| c.is_ascii_alphabetic()) { "" } else { "x" };
    format!("{lead}{clean}COMP")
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
    // The rest only stands in answers about built-in operators, see `learned.rs`.
    /// Parameters that TouchDesigner shows in one line.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<String>>,
    /// `text` or `table` where a person writes the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hangs: bool,
    /// TouchDesigner refused to make one, and another operator had to become it. What such a one starts with is not known, so no program gets one that way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
    /// What two new operators do not agree about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub varies: Vec<String>,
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
    // As in `Learned`, the rest belongs to built-in operators.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_labels: Option<Vec<String>>,
    /// Somebody reviewed that the items of the menu follow a mode, a file or a device, so another operator may offer more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grows: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// Kept for old projects and not shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Numbered list that it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
    /// The highest number of a menu whose items have no names, where somebody reviewed that and this answer fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbers: Option<u32>,
    /// Facts that belong to one operator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub varies: Vec<String>,
    /// Facts that TouchDesigner told and that are left out here, because nothing shows that they name no computer, device, file or person. Of a menu the
    /// known items stay.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filtered: Vec<String>,
}

/// Whether a project with this catalog can open what was learned from the same build. The rest waits to be learned again. `t` may hold an
/// earlier version of the list.
pub fn check(c: &Custom, t: &Target) -> Res<()> {
    let build = &t.catalog.build;
    let mut c = c.clone();
    c.components.retain(|_, x| x.build == *build);
    if c.build != *build {
        (c.build, c.classes) = (build.clone(), BTreeMap::new());
    }
    let (mut catalog, mut adapters) = t.clone().into_parts();
    for n in c.components.keys().chain(c.classes.keys()) {
        catalog.classes.remove(n);
        adapters.classes.remove(n);
    }
    c.extend(Target::new(catalog, adapters)?).map(|_| ())
}

impl Custom {
    pub fn parse(text: &str) -> Res<Custom> {
        let c: Custom =
            serde_json::from_str(text).map_err(|e| Diagnostic::error("E401", format!("invalid list of custom operators: {e}")))?;
        if c.format != FORMAT {
            let m = format!("the list of custom operators has the format `{}`, this version reads `{FORMAT}`", c.format);
            return Err(Diagnostic::error("E401", m).fix("delete the list and run `tdl schema learn` again", None));
        }
        Ok(c)
    }

    /// Whether all of it was learned from this build.
    pub fn is_of(&self, build: &str) -> bool {
        self.build == build && self.components.values().all(|x| x.build == build)
    }

    /// The target with these classes. A class of the catalog keeps its entry.
    pub fn extend(&self, t: Target) -> Res<Target> {
        let help = t.help();
        let (mut catalog, mut adapters) = t.into_parts();
        if self.build != catalog.build {
            let m = format!("the custom operators were learned from build {}, the catalog describes {}", self.build, catalog.build);
            return Err(Diagnostic::error("E401", m).fix("run `tdl schema learn` again", None));
        }
        let source = format!("TouchDesigner {}", self.build);
        let mut tox = BTreeMap::new();
        for (name, x) in &self.components {
            let bad = |m: String| Err(Diagnostic::error("E401", format!("component {name} from {}: {m}", x.path)));
            if x.build != catalog.build {
                return Err(Diagnostic::error(
                    "E401",
                    format!("{} was learned from build {}, the catalog describes {}", x.path, x.build, catalog.build),
                )
                .fix(format!("run `tdl schema learn {}` again", x.path), None));
            }
            if catalog.classes.contains_key(name) || self.classes.contains_key(name) || !name.ends_with("COMP") {
                return bad("its name is taken by an operator, or does not end with COMP; learn it with another `--as NAME`".into());
            }
            let Some(base) = catalog.classes.get(&x.class).filter(|c| c.family == "COMP") else {
                return bad(format!("{} is no component class of the catalog", x.class));
            };
            if let Some(p) = x.interface.params.values().find(|p| !known(&catalog, &p.ty)) {
                return bad(format!("it has a parameter of unknown type {}", p.ty));
            }
            let source = format!("{} in TouchDesigner {}", x.path, x.build);
            let mut class = x.interface.class(&catalog, &source);
            // Everything that the class has, and what the file adds.
            let mut params = base.params.clone();
            params.extend(class.params.iter().map(|(k, v)| (k.clone(), v.clone())));
            (class.parent, class.file, class.params, class.groups) = (x.class.clone(), "tox".into(), params, base.groups.clone());
            catalog.classes.insert(name.clone(), class);
            adapters.classes.insert(name.clone(), x.interface.contract(&source));
            let keeps = Keeps {
                classes: vec![name.clone()],
                contents: Contents::Own,
                draws: vec![],
                drawn_by: vec![],
                brings: None,
                evidence: Proof::Confirmed,
                source: format!("what is inside belongs to the file {}", x.path),
            };
            tox.insert(name.clone(), Sourced { tox: x.clone(), keeps });
        }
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
            let class = k.class(&catalog, &source);
            catalog.classes.insert(name.clone(), class);
            adapters.classes.entry(name.clone()).or_insert_with(|| k.contract(&source));
        }
        // The learned contracts come from this very build.
        Ok(Target::joined(catalog, adapters)?.with_tox(tox).with_texts(help))
    }
}

fn known(c: &Catalog, ty: &str) -> bool {
    c.types.contains_key(ty)
}

impl Learned {
    fn contract(&self, source: &str) -> Contract {
        Contract {
            capability: Capability::StructuralRules,
            evidence: source.into(),
            input_family: None,
            effects: vec![],
            // Nothing tells whether a plugin remembers something, so a change of it needs an approval like that of any unknown operator.
            stateful: true,
            delayed_params: vec![],
            units: BTreeMap::new(),
            state_safe_params: vec![],
            model: None,
        }
    }

    fn class(&self, c: &Catalog, source: &str) -> Class {
        // Where the answer only says that it is a reference, the style names its type.
        let ty = |p: &Told| Some(format!("Par{}", p.style)).filter(|t| p.ty == "ParOP" && known(c, t)).unwrap_or_else(|| p.ty.clone());
        let fact =
            |v: &Value| Some(Fact { value: v.clone(), evidence: Evidence::Observed, source: source.into() }).filter(|f| !f.value.is_null());
        let menu =
            |values: &Vec<String>| Menu { values: values.clone(), evidence: Evidence::Observed, source: source.into(), ..Menu::default() };
        let param = |p: &Told| Param {
            ty: ty(p),
            page: p.page.clone(),
            label: Some(p.label.clone()),
            style: Some(p.style.clone()),
            // A plugin may change its menus while it runs, so an unknown word is only a warning.
            menu: p.menu.as_ref().map(menu),
            default: fact(&p.default),
            range: p.range.as_ref().filter(|r| r.iter().any(|x| !x.is_null())).and_then(|r| fact(&serde_json::json!(r))),
            ..Param::default()
        };
        Class {
            family: self.family.clone(),
            parent: self.family.clone(),
            file: "custom".into(),
            inputs: Some(Fact { value: [self.min_inputs, self.max_inputs], evidence: Evidence::Observed, source: source.into() }),
            observed: Some(Observed {
                outputs: Some(self.outputs),
                content: None,
                hangs: false,
                refused: false,
                added: vec![],
                left_out: 0,
                source: source.into(),
            }),
            params: self.params.iter().map(|(k, p)| (k.clone(), param(p))).collect(),
            ..Class::default()
        }
    }
}
