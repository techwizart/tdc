//! Tolerant reading of a TDXN document into a snapshot. What it cannot interpret stays as opaque data.
use super::{MAX_SLOTS, SYNTHETIC, check_schema, too_far, whole};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tdc_backend::snapshot::{HostDriver, Object, Snapshot};
use tdc_ir::graph::{UNDER, inward, resolve, valid_name};
use tdc_schema::schema::{ParKind, Target};
use tdc_syntax::diag::{Diagnostic, Res};

/// Operator keys that the common snapshot model represents. Everything else is preserved as opaque data.
const KNOWN: &[&str] = &["name", "type", "position", "parameters", "inputs"];

/// Reads a TDXN document. Names become synthetic logical ids `PATCH/NAME`, in a component `PATCH/COMPONENT/@/NAME`.
pub fn read(doc: &Value, patch: &str, t: &Target) -> Res<Snapshot> {
    check_schema(doc)?;
    let text = |k: &str| doc[k].as_str().unwrap_or_default();
    let mut s = Snapshot::empty(text("network_path"), SYNTHETIC, SYNTHETIC, text("td_build"));
    s.synthetic_identity = true;
    let kept: Map<String, Value> = doc
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| {
            !["format", "version", "generator", "td_build", "network_path", "operators", "type_defaults"].contains(&k.as_str())
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if kept.iter().any(|(k, v)| k != "options" || *v != json!({"include_dat_content": false})) {
        s.opaque = json!({"tdxn": kept});
    }
    read_network(&doc["operators"], &doc["type_defaults"], text("network_path"), ("", patch), t, &mut s.objects)?;
    s.validate()?;
    Ok(s)
}

/// `home` is the name of the component around, empty at the top, and the prefix of the identities in it. `root` is the path of the whole network.
fn read_network(ops: &Value, defaults: &Value, root: &str, home: (&str, &str), t: &Target, out: &mut Vec<Object>) -> Res<()> {
    for op in ops.as_array().into_iter().flatten() {
        let mut o = object(op, defaults, root, home, t)?;
        // A component of a known class is read with its network. Everything else keeps it as it is.
        let known =
            t.catalog.classes.get(&o.class).is_some_and(|c| c.family == "COMP") && valid_name(op["name"].as_str().unwrap_or_default());
        let inner = o.opaque["tdxn"]["children"].as_array().is_some_and(|c| !c.is_empty());
        if !known || !inner {
            out.push(o);
            continue;
        }
        let children = o.opaque["tdxn"].as_object_mut().and_then(|m| m.remove("children")).unwrap_or_default();
        if o.opaque["tdxn"].as_object().is_some_and(Map::is_empty) {
            o.opaque = Value::Null;
        }
        o.logical_id = o.logical_id.map(|i| format!("{i}/@"));
        let (name, id) = (o.name.clone(), o.logical_id.clone().unwrap_or_default());
        out.push(o);
        read_network(&children, defaults, root, (&name, &id), t, out)?;
    }
    Ok(())
}

fn object(op: &Value, defaults: &Value, root: &str, (home, patch): (&str, &str), t: &Target) -> Res<Object> {
    let own = op["name"].as_str().unwrap_or_default();
    let name = &if home.is_empty() { own.to_string() } else { format!("{home}/{own}") };
    // A name in a component counts from there. At the top it stays as it is.
    let full = |x: &str| if home.is_empty() { x.to_string() } else { resolve(name, x) };
    let class = op["type"].as_str().unwrap_or_default();
    let merged = with_defaults(op, &defaults[class]);
    let declared = t.catalog.classes.get(class);
    // A program can never contain an operator of an unknown class or with an invalid name, so nothing may claim one.
    let logical_id = (declared.is_some() && valid_name(own)).then(|| format!("{patch}/{own}"));
    let mut o = Object { name: name.clone(), class: class.into(), logical_id, ..Object::default() };
    o.position = merged.get("position").and_then(|p| Some([p[0].as_f64()?, p[1].as_f64()?]));
    for (k, v) in merged.get("parameters").and_then(Value::as_object).into_iter().flatten() {
        let d = match v {
            Value::String(x) if !home.is_empty() && !x.starts_with(['=', '~']) && matches!(t.kind(class, k), ParKind::Ref(_)) => {
                HostDriver::Constant { value: json!(inward(root, &format!("{root}/{name}"), x)) }.json()
            }
            v => driver(v, || t.kind(class, k)).json(),
        };
        o.params.insert(k.clone(), d);
    }
    o.inputs = inputs(name, merged.get("inputs"), &full)?;
    let table = t.text(class).is_some_and(|k| k.table);
    o.content = if table { cells(&merged) } else { content(&merged) };
    // One component above is what the language can say. Everything else stays as it is.
    let above = inputs(name, merged.get("comp_inputs"), &full)?;
    let above = if let [w] = &above[..] { w["src"].as_str().filter(|_| w["out"] == 0) } else { None };
    if let Some(name) = above {
        o.params.insert(UNDER.into(), HostDriver::Constant { value: json!(name) }.json());
    }
    let known =
        |k: &str| KNOWN.contains(&k) || o.content.is_some() && k.starts_with("dat_content") || above.is_some() && k == "comp_inputs";
    let rest: Map<String, Value> = merged.into_iter().filter(|(k, _)| !known(k)).collect();
    if !rest.is_empty() {
        o.opaque = json!({"tdxn": rest});
    }
    Ok(o)
}

/// Shared defaults are expanded, so re-export states them on every operator.
fn with_defaults(op: &Value, defaults: &Value) -> Map<String, Value> {
    let mut merged = op.as_object().cloned().unwrap_or_default();
    for (k, v) in defaults.as_object().into_iter().flatten() {
        if k != "parameters" {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
            continue;
        }
        let own = merged.entry("parameters").or_insert_with(|| json!({}));
        for (p, x) in v.as_object().into_iter().flatten() {
            if own.get(p).is_none() {
                own[p] = x.clone();
            }
        }
    }
    merged
}

/// Inverse of `shorthand`.
fn driver(v: &Value, kind: impl Fn() -> ParKind) -> HostDriver {
    let expression = |e: &str| HostDriver::Expression { expr: e.into() };
    let bind = |e: &str| HostDriver::Bind { expr: e.into() };
    match v {
        Value::String(x) if x.starts_with('=') => expression(&x[1..]),
        Value::String(x) if x.starts_with('~') => bind(&x[1..]),
        Value::Object(x) if x.contains_key("expr") => expression(x["expr"].as_str().unwrap_or_default()),
        Value::Object(x) => bind(x["bind"].as_str().unwrap_or_default()),
        // YAML writers may drop the fraction, so a number takes the kind of its parameter.
        Value::Number(n) if kind() == ParKind::Float => HostDriver::Constant { value: json!(n.as_f64()) },
        x => HostDriver::Constant { value: x.clone() },
    }
}

/// Wires by slot. `full` gives the name of a source from the root.
fn inputs(name: &str, list: Option<&Value>, full: &dyn Fn(&str) -> String) -> Res<Vec<Value>> {
    let mut slots: BTreeMap<u64, Value> = BTreeMap::new();
    for (i, w) in list.and_then(Value::as_array).into_iter().flatten().enumerate() {
        let (slot, wire) = match w {
            Value::String(x) => (i as u64, json!({"src": full(x), "out": 0})),
            Value::Null => continue,
            w => (
                whole(&w["index"]).unwrap_or(i as u64),
                json!({"src": full(w["source"].as_str().unwrap_or_default()), "out": whole(&w["out"]).unwrap_or(0)}),
            ),
        };
        if slot >= MAX_SLOTS {
            return Err(too_far(name, slot));
        }
        if slots.insert(slot, wire).is_some() {
            return Err(Diagnostic::error("E320", format!("{name} repeats input {slot}")));
        }
    }
    let width = slots.keys().last().map_or(0, |k| k + 1);
    Ok((0..width).map(|i| slots.remove(&i).unwrap_or(Value::Null)).collect())
}

/// The rows of a table as one text, unless a cell holds what separates them.
fn cells(op: &Map<String, Value>) -> Option<String> {
    let rows = op.get("dat_content").filter(|_| op.get("dat_content_format").is_some_and(|f| f == "table"))?.as_array()?;
    let row = |r: &Value| {
        let cells = r.as_array()?.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?;
        (!cells.is_empty() && !cells.iter().any(|c| c.contains(['\t', '\n', '\r']))).then(|| cells.join("\t"))
    };
    let rows = rows.iter().map(row).collect::<Option<Vec<_>>>()?;
    // One row with one empty cell would read back as an empty table.
    (rows != [""]).then(|| rows.join("\n"))
}

/// Tables and unlabelled content of other operators stay opaque. Plain text is comparable.
fn content(op: &Map<String, Value>) -> Option<String> {
    if op.get("dat_content_format").is_some_and(|f| f != "text") {
        return None;
    }
    match op.get("dat_content")? {
        Value::String(x) => Some(x.clone()),
        Value::Array(a) if a.iter().all(Value::is_string) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")),
        _ => None,
    }
}
