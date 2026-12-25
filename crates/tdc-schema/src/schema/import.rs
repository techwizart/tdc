//! Normalizes the output of the extractor into a catalog. Everything that comes from the help stays a hint.
use super::{CATALOG_FORMAT, Catalog, Class, Evidence, Fact, Menu, Param, Params, bad};
use crate::canon::sha256_hex;
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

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
            classes.insert(name.clone(), class(name, op)?);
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
}

fn class(name: &str, op: &Value) -> Res<Class> {
    let mut groups = BTreeMap::new();
    let mut group_of = BTreeMap::new();
    for (g, x) in op["groups"].as_object().into_iter().flatten() {
        let members = strings(&x["members"]);
        group_of.extend(members.iter().map(|m| (m.clone(), g)));
        if members.len() > 1 {
            groups.insert(g.clone(), members);
        }
    }
    let Some(raw) = op["params"].as_object() else { return bad(format!("class {name} has no parameter table")) };
    let mut params = Params::default();
    for (p, x) in raw {
        let Some(ty) = opt_str(x, "type") else { return bad(format!("{name}.{p} has no type")) };
        let group = group_of.get(p).filter(|g| **g != p).map(|g| g.to_string());
        params.insert(p.clone(), param(x, ty, group));
    }
    let docs = &op["docs"];
    let indices = docs["input_indices"].as_array().into_iter().flatten();
    Ok(Class {
        family: opt_str(op, "family").unwrap_or_default(),
        parent: opt_str(op, "parent").unwrap_or_default(),
        file: opt_str(op, "file").unwrap_or_default(),
        doc: opt_str(docs, "title"),
        input_indices_hint: indices.filter_map(|i| i.as_u64().map(|i| i as u32)).collect(),
        max_inputs_hint: docs["max_inputs_hint"].as_u64().map(|i| i as u32),
        params,
        groups,
    })
}

fn param(x: &Value, ty: String, group: Option<String>) -> Param {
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
    Param {
        page: opt_str(x, "page").unwrap_or_default(),
        label: None,
        style,
        help_style,
        group,
        menu: x.get("menu_hint").map(|m| Menu {
            values: strings(&m["values"]),
            closed: false,
            evidence: Evidence::Hint,
            source: opt_str(m, "source").unwrap_or_default(),
        }),
        default: hint("default_hint"),
        range: hint("range_hint"),
        unit: None,
        conflicts,
        ty,
    }
}

/// The texts in a list.
fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect()
}
