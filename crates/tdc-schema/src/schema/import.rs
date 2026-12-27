//! Normalizes the output of the extractor into a catalog. Everything that comes from the help stays a hint.
mod menus;

pub use menus::{BORROWED, NEIGHBOURS, QUOTES, REPEATED};

use super::texts::Said;
use super::{CATALOG_FORMAT, Catalog, Class, Discrepancy, Evidence, Fact, LABEL, ParKind, Param, Params, Texts, bad};
use crate::learned::LEARNED_ENDING;
use menus::Row;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

/// Format of the output of `tools/schema/extract/`.
const EXTRACT_FORMAT: &str = "tdl.extract/2";

#[derive(Deserialize)]
struct Extract {
    build: String,
    /// Build and platform that the files name, where somebody gave another one.
    #[serde(default)]
    files_of: Vec<String>,
    types: BTreeMap<String, String>,
    operators: BTreeMap<String, Operator>,
}

#[derive(Deserialize)]
struct Operator {
    family: String,
    parent: String,
    file: String,
    params: BTreeMap<String, Raw>,
    groups: BTreeMap<String, Raw>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    docs: Docs,
}

#[derive(Default, Deserialize)]
struct Docs {
    title: Option<String>,
    #[serde(default)]
    input_indices: Vec<u32>,
    max_inputs_hint: Option<u32>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    inputs: BTreeMap<u32, String>,
}

#[derive(Deserialize)]
struct Hint {
    value: Value,
    sources: Vec<String>,
}

/// A parameter, or a group of them, as the sources have it.
#[derive(Deserialize)]
struct Raw {
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    page: String,
    style: Option<String>,
    help_style: Option<String>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    help: String,
    /// What the page of the operator says where the parameter help is silent.
    #[serde(default)]
    text: String,
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    lists: Vec<Vec<Row>>,
    default_hint: Option<Hint>,
    range_hint: Option<Hint>,
}

impl Catalog {
    pub fn import(raw: &[u8]) -> Res<Catalog> {
        Self::import_with_texts(raw, false).map(|x| x.0)
    }

    /// Normalizes the output of the extractor. The texts keep their first sentences, or everything if `complete`.
    pub fn import_with_texts(raw: &[u8], complete: bool) -> Res<(Catalog, Texts)> {
        let v: Value = serde_json::from_slice(raw).map_err(|e| Diagnostic::error("E401", format!("extractor output is not JSON: {e}")))?;
        if v["format"] != EXTRACT_FORMAT {
            let m = format!(
                "this is no extractor output of format `{EXTRACT_FORMAT}`; make it with `tdl schema generate --raw FILE` of this version"
            );
            return bad(m);
        }
        let x: Extract = serde_json::from_value(v).map_err(|e| Diagnostic::error("E401", format!("invalid extractor output: {e}")))?;
        let Some((build, platform)) = x.build.split_once(' ') else {
            return bad("extractor output has no `build platform` string");
        };
        let mut c = Catalog {
            format: CATALOG_FORMAT.into(),
            build: build.into(),
            platform: platform.into(),
            provenance: BTreeMap::from([
                ("declared_fields".into(), "tdi static AST".into()),
                ("help".into(), "Config/TDParameterHelp.json and OfflineHelp pages; hints only".into()),
            ]),
            types: x.types,
            unknown_metadata: ["parameter_defaults", "numeric_limits", "enum_items", "port_constraints", "availability", "cook_semantics"]
                .map(String::from)
                .to_vec(),
            classes: BTreeMap::new(),
        };
        if !x.files_of.is_empty() {
            c.provenance.insert(LABEL.into(), labelled(&c, &x.files_of.join(", ")));
        }
        let mut said = BTreeMap::new();
        for (name, op) in &x.operators {
            let mut s = Said::default();
            c.classes.insert(name.clone(), class(&c, op, &mut s));
            said.insert(name.clone(), s);
        }
        by_example(&mut c, &x.operators, &mut said);
        c.validate()?;
        let texts = Texts::join(&c, said, complete);
        Ok((c, texts))
    }
}

fn labelled(c: &Catalog, files: &str) -> String {
    format!(
        "\"{}\" is a label that somebody gave: the files that these declarations were read from name the {files}. Only answers in the file \
         `td-{}{LEARNED_ENDING}` come from a running TouchDesigner of the labelled build",
        c.target(),
        c.key()
    )
}

/// The first text that says something, on one line.
fn first<'a>(all: impl IntoIterator<Item = &'a str>) -> String {
    all.into_iter().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).find(|t| !t.is_empty()).unwrap_or_default()
}

/// Label and description of a parameter: its own, or else what stands in the list of its group, or else those of the group.
fn words(name: &str, x: &Raw, group: Option<&Raw>) -> (String, String) {
    let row = group.iter().flat_map(|g| g.lists.iter().flatten()).find(|r| r.name == name);
    let (label, about) = row.map_or(("", ""), |r| r.words());
    let of_group = group.map_or(["", "", ""], |g| [&g.label, &g.help, &g.text]);
    (first([&x.label, label, of_group[0]]), first([&x.help, &x.text, about, of_group[1], of_group[2]]))
}

fn class(c: &Catalog, op: &Operator, said: &mut Said) -> Class {
    let mut group_of: BTreeMap<&str, (&String, &Raw)> = BTreeMap::new();
    for (g, x) in &op.groups {
        group_of.extend(x.members.iter().map(|m| (m.as_str(), (g, x))));
    }
    let title = op.docs.title.as_deref().unwrap_or("");
    said.about = (first([op.label.as_str()]), first([&op.summary, &op.docs.summary].map(String::as_str)));
    said.inputs = op.docs.inputs.iter().map(|(i, t)| (*i, first([t.as_str()]))).collect();
    let mut one = |(p, x): (&String, &Raw)| {
        let group = group_of.get(p.as_str()).copied();
        let is_param = |n: &str| op.params.contains_key(n);
        let mut param = param(x, group.map(|g| g.1));
        said.params.insert(p.clone(), words(p, x, group.map(|g| g.1)));
        param.group = group.map(|g| g.0).filter(|g| *g != p).cloned();
        if matches!(c.kind(&param), ParKind::Menu | ParKind::OpenMenu) {
            let mut read = menus::of(p, x, group.map(|g| g.1), &is_param);
            param.conflicts.append(&mut read.conflicts);
            let marked = read.default.take();
            let marked = marked.map(|v| Fact { value: v.into(), evidence: Evidence::Hint, source: title.into() });
            param.default = param.default.or(marked);
            if !read.about.is_empty() {
                said.items.insert(p.clone(), read.about.iter().map(|(v, t)| (v.clone(), first([t.as_str()]))).collect());
            }
            param.menu = read.menu(title.into());
        }
        (p.clone(), param)
    };
    Class {
        family: op.family.clone(),
        parent: op.parent.clone(),
        file: op.file.clone(),
        doc: op.docs.title.clone(),
        input_indices_hint: op.docs.input_indices.clone(),
        max_inputs_hint: op.docs.max_inputs_hint,
        params: op.params.iter().map(&mut one).collect::<Params>(),
        groups: op.groups.iter().filter(|g| g.1.members.len() > 1).map(|(g, x)| (g.clone(), x.members.clone())).collect(),
        observed: None,
    }
}

fn param(x: &Raw, group: Option<&Raw>) -> Param {
    // Without a declared style the one of the group is better than none.
    let of_group = || group.filter(|_| x.style.is_none()).and_then(|g| g.help_style.clone());
    let help_style = x.help_style.clone().or_else(of_group);
    let mut conflicts = vec![];
    if let (Some(a), Some(b)) = (&x.style, &help_style)
        && a != b
    {
        conflicts.push(Discrepancy::style(a, b));
    }
    let hint = |h: &Option<Hint>| {
        h.as_ref().map(|h| Fact { value: h.value.clone(), evidence: Evidence::Hint, source: Value::from(h.sources.clone()).to_string() })
    };
    Param {
        ty: x.ty.clone(),
        page: x.page.clone(),
        label: None,
        style: x.style.clone(),
        help_style,
        group: None,
        menu: None,
        default: hint(&x.default_hint),
        range: hint(&x.range_hint),
        unit: None,
        conflicts,
        read_only: false,
        dynamic: vec![],
        filtered: vec![],
    }
}

/// Menus that the help lists for other classes of the family only.
fn by_example(c: &mut Catalog, ops: &BTreeMap<String, Operator>, said: &mut BTreeMap<String, Said>) {
    let mut known = menus::Examples::default();
    let help = |class: &str, p: &str| ops[class].params[p].help.as_str();
    for (n, k) in &c.classes {
        k.params.iter().filter(|(_, x)| c.kind(x) == ParKind::Menu).for_each(|(p, x)| known.add(n, &k.family, p, help(n, p), x));
    }
    let found: Vec<(String, String, _)> = c
        .classes
        .iter()
        .flat_map(|(n, k)| k.params.iter().filter(|(_, x)| x.menu.is_none() && c.kind(x) == ParKind::Menu).map(move |(p, x)| (n, k, p, x)))
        .filter_map(|(n, k, p, x)| Some((n.clone(), p.clone(), known.find(&k.family, p, help(n, p), x)?)))
        .collect();
    for (n, p, (class, param, m)) in found {
        let items = said.get(&class).and_then(|s| s.items.get(&param)).cloned();
        if let (Some(s), Some(items)) = (said.get_mut(&n), items) {
            s.items.insert(p.clone(), items);
        }
        if let Some(x) = c.classes.get_mut(&n).and_then(|k| k.params.get_mut(&p)) {
            x.menu = Some(m);
        }
    }
}
