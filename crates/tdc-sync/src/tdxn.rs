//! TDXN 2.2 emission, parsing and validation. Documents carry no live identity.
mod read;
mod strict;

pub use read::read;
pub use strict::{check, validate};

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use tdc_backend::snapshot::{Object, Snapshot, physical_at};
use tdc_ir::graph::{CONTROLS, Driver, Graph, ROOT_NAME, TOX, UNDER, folder_of, is_state, relative};
use tdc_schema::schema::{ParKind, Target};
use tdc_syntax::diag::{Diagnostic, Res};

const SCHEMA: &str = include_str!("../../../schemas/tdxn/tdxn.schema.yaml");
/// Session name of snapshots that were not read from a host.
pub const SYNTHETIC: &str = "document";
const MAX_SLOTS: u64 = 4096;

fn schema() -> &'static jsonschema::Validator {
    static V: OnceLock<jsonschema::Validator> = OnceLock::new();
    V.get_or_init(|| {
        let s: Value = serde_yaml_ng::from_str(SCHEMA).expect("embedded schema is YAML");
        jsonschema::validator_for(&s).expect("embedded schema is valid")
    })
}

/// The content that a fresh import of this graph should have. Identity is synthetic.
pub fn snapshot_of(g: &Graph) -> Res<Snapshot> {
    g.require_applicable()?;
    let name = |id: &str| g.name_of(id);
    let mut s = Snapshot::empty(&g.root, SYNTHETIC, SYNTHETIC, &g.build);
    s.synthetic_identity = true;
    for n in &g.nodes {
        let wire = |w: &Option<tdc_ir::graph::Wire>| w.as_ref().map_or(Value::Null, |w| json!({"src": name(&w.src), "out": w.out}));
        let params: BTreeMap<String, Value> = n
            .params
            .iter()
            .filter_map(|(k, d): (&String, &Driver)| Some((k.clone(), physical_at(&n.name, &d.logical()?, &name))))
            .collect();
        s.objects.push(Object {
            name: n.name.clone(),
            class: n.class.clone(),
            logical_id: Some(n.id.clone()),
            inputs: n.inputs.iter().map(wire).collect(),
            params,
            content: n.content.as_ref().map(|c| c.text.clone()),
            position: Some(n.position.map(|x| x as f64)),
            ..Object::default()
        });
    }
    Ok(s)
}

fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 { json!(x as i64) } else { json!(x) }
}

/// Prints a driver as a TDXN parameter value.
fn shorthand(o: &Object, k: &str, v: &Value) -> Res<Value> {
    let deny =
        |code: &str, m: &str| Err(Diagnostic::error(code, format!("{}.{k}: {m}", o.name)).path(o.logical_id.as_deref().unwrap_or(&o.name)));
    match v["mode"].as_str() {
        Some("constant") => match &v["value"] {
            Value::String(s) if s.starts_with(['=', '~']) => deny("E610", "a constant string with this prefix would become code in TDXN"),
            x @ (Value::String(_) | Value::Number(_) | Value::Bool(_)) => Ok(x.clone()),
            _ => deny("E460", "TDXN cannot represent this value"),
        },
        Some("expression") => Ok(json!(format!("={}", v["expr"].as_str().unwrap_or_default()))),
        Some("bind") => Ok(json!(format!("~{}", v["expr"].as_str().unwrap_or_default()))),
        Some("export") => {
            deny("E460", "TDXN has no form for a CHOP export; use the `references` policy or apply the plan through a host adapter")
        }
        _ => deny("E460", "TDXN cannot represent this driver"),
    }
}

/// The TDXN document as JSON. Opaque data that came from TDXN is written back unchanged. For networks without components: only a catalog
/// tells which texts in a component are paths, see `export`.
pub fn document(s: &Snapshot, generator: &str) -> Res<Value> {
    export(s, generator, None)
}

/// A text of names or paths, without a pattern.
fn paths(x: &str) -> bool {
    let plain = |w: &str| w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '.'));
    x.split_whitespace().next().is_some() && x.split_whitespace().all(plain)
}

/// Prints every name in the text of an operator parameter another way.
fn each(x: &str, f: &dyn Fn(&str) -> String) -> String {
    x.split_whitespace().map(f).collect::<Vec<_>>().join(" ")
}

/// Like `document`. With a catalog, components are written with their networks.
pub fn export(s: &Snapshot, generator: &str, t: Option<&Target>) -> Res<Value> {
    let inside = |o: &&Object| o.name.contains('/') && (t.is_none() || s.object(folder_of(&o.name)).is_none());
    if let Some(o) = s.objects.iter().find(inside) {
        return Err(Diagnostic::error("E460", format!("{} is inside a component, which this TDXN export does not cover", o.name)));
    }
    let find = |is: fn(&Object) -> bool| s.objects.iter().find(|o| is(o));
    let refused = [
        (find(|o| o.name == ROOT_NAME || o.params.contains_key(CONTROLS)), "has controls"),
        (find(|o| o.params.contains_key(TOX)), "comes from a .tox file"),
        (find(|o| o.params.keys().any(|k| is_state(k))), "has `:flags` or `:initial`"),
    ];
    if let Some((o, what)) = refused.into_iter().find_map(|(o, what)| Some((o?, what))) {
        let m = format!("{} {what}, which this TDXN export does not cover; send it through the bridge", o.name);
        return Err(Diagnostic::error("E460", m).path(o.logical_id.as_deref().unwrap_or(&o.name)));
    }
    let ops = network(s, "", t)?;
    let mut d = s.opaque["tdxn"].as_object().cloned().unwrap_or_default();
    let content = s.objects.iter().any(|o| o.content.is_some() || o.opaque["tdxn"].get("dat_content").is_some());
    d.insert("format".into(), json!("tdxn"));
    d.insert("version".into(), json!("2.2"));
    d.insert("generator".into(), json!(generator));
    d.insert("td_build".into(), json!(s.build));
    d.insert("network_path".into(), json!(s.root));
    let options = d.entry("options").or_insert_with(|| json!({}));
    options["include_dat_content"] = json!(content || options["include_dat_content"] == true);
    d.insert("operators".into(), Value::Array(ops));
    Ok(Value::Object(d))
}

/// Operators of one network.
fn network(s: &Snapshot, home: &str, t: Option<&Target>) -> Res<Vec<Value>> {
    s.objects.iter().filter(|o| folder_of(&o.name) == home).map(|o| operator(s, o, home, t)).collect()
}

/// One operator of the network `home`, with its own network. In a component a name goes from where it stands.
fn operator(s: &Snapshot, o: &Object, home: &str, t: Option<&Target>) -> Res<Value> {
    let from = |x: &str| if home.is_empty() { x.to_string() } else { relative(&o.name, x) };
    let mut m = o.opaque["tdxn"].as_object().cloned().unwrap_or_default();
    m.insert("name".into(), json!(o.name.rsplit('/').next()));
    m.insert("type".into(), json!(o.class));
    if let Some(p) = o.position {
        m.insert("position".into(), Value::Array(p.map(number).to_vec()));
    }
    if let Some(above) = o.params.get(UNDER).and_then(|v| v["value"].as_str()) {
        m.insert("comp_inputs".into(), json!([from(above)]));
    }
    let mut params = Map::new();
    for (k, v) in o.params.iter().filter(|p| p.0 != UNDER) {
        let path = t.filter(|_| !home.is_empty() && v["mode"] == "constant").map(|t| t.kind(&o.class, k));
        let v = match (path, v["value"].as_str()) {
            (Some(ParKind::Ref(_)), Some(x)) if paths(x) => json!({"mode": "constant", "value": each(x, &from)}),
            _ => v.clone(),
        };
        params.insert(k.clone(), shorthand(o, k, &v)?);
    }
    if !params.is_empty() {
        m.insert("parameters".into(), Value::Object(params));
    }
    if !o.inputs.is_empty() {
        let wire = |w: &Value| match (w["src"].as_str().map(from), w["out"].as_u64()) {
            (None, _) => Value::Null,
            (Some(src), Some(out)) if out > 0 => json!({"source": src, "out": out}),
            (Some(src), _) => json!(src),
        };
        m.insert("inputs".into(), o.inputs.iter().map(wire).collect());
    }
    if let Some(c) = &o.content {
        let table = t.and_then(|t| t.text(&o.class)).is_some_and(|k| k.table);
        let rows = || c.split('\n').map(|r| r.split('\t').collect::<Vec<_>>()).collect::<Vec<_>>();
        m.insert(
            "dat_content".into(),
            if !table {
                json!(c)
            } else if c.is_empty() {
                json!([])
            } else {
                json!(rows())
            },
        );
        m.insert("dat_content_format".into(), json!(if table { "table" } else { "text" }));
    }
    let children = network(s, &o.name, t)?;
    if !children.is_empty() {
        m.insert("children".into(), Value::Array(children));
    }
    Ok(Value::Object(m))
}

/// YAML text with a fixed, readable key order.
pub fn yaml(doc: &Value) -> String {
    const ORDER: &[&str] = &[
        "format",
        "version",
        "generator",
        "td_build",
        "network_path",
        "options",
        "name",
        "type",
        "position",
        "inputs",
        "parameters",
        "dat_content_format",
        "dat_content",
        "operators",
    ];
    fn ordered(v: &Value) -> serde_yaml_ng::Value {
        use serde_yaml_ng::{Mapping, Value as Y};
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort_by_key(|k| (ORDER.iter().position(|o| o == k).unwrap_or(ORDER.len()), *k));
                Y::Mapping(keys.into_iter().map(|k| (Y::String(k.clone()), ordered(&m[k]))).collect::<Mapping>())
            }
            Value::Array(a) => Y::Sequence(a.iter().map(ordered).collect()),
            x => serde_yaml_ng::to_value(x).expect("scalar"),
        }
    }
    serde_yaml_ng::to_string(&ordered(doc)).expect("serializable")
}

/// Parses TDXN text. YAML is a superset of the older JSON form.
pub fn parse(text: &str) -> Res<Value> {
    serde_yaml_ng::from_str(text).map_err(|e| Diagnostic::error("E330", format!("not a TDXN document: {e}")))
}

fn check_schema(doc: &Value) -> Res<()> {
    // The published schema joins overlapping alternatives with `oneOf`, which refuses every legacy
    // `{index, source}` list and every empty list. A value that fits several alternatives is valid.
    let overlap = |e: &jsonschema::ValidationError| matches!(e.kind(), jsonschema::error::ValidationErrorKind::OneOfMultipleValid { .. });
    match schema().iter_errors(doc).find(|e| !overlap(e)) {
        None => Ok(()),
        Some(e) => {
            let mut m = e.to_string();
            if m.len() > 400 {
                m = m.chars().take(400).collect::<String>() + "...";
            }
            Err(Diagnostic::error("E330", format!("{}: {m}", e.instance_path())).contract("tdxn.schema.yaml"))
        }
    }
}

/// JSON Schema counts 1.0 as an integer, so a float form must not fall back to a default.
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().map(|x| x as u64))
}

/// Uses the names of a compiled graph to give document operators the graph's logical ids.
/// This is an explicit assumption for previews. It is never evidence of live ownership.
pub fn assume_identity(s: &mut Snapshot, g: &Graph) {
    for o in s.objects.iter_mut().filter(|_| s.synthetic_identity) {
        if let Some(n) = g.nodes.iter().find(|n| n.name == o.name) {
            o.logical_id = Some(n.id.clone());
        }
    }
}
