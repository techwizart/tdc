//! TDXN 2.2 emission, parsing and validation. Documents carry no live identity.
use crate::snapshot::{Object, Snapshot, physical_at};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tdc_ir::graph::{Driver, Graph, valid_name};
use tdc_schema::schema::{Evidence, ParKind, Param, Target, nearest};
use tdc_syntax::diag::{Diagnostic, Res};

const SCHEMA: &str = include_str!("../../../schemas/tdxn/tdxn.schema.yaml");
/// Session name of snapshots that were not read from a host.
pub const SYNTHETIC: &str = "document";
const MAX_SLOTS: u64 = 4096;
/// Operator keys that the common snapshot model represents. Everything else is preserved as opaque data.
const KNOWN: &[&str] = &["name", "type", "position", "parameters", "inputs"];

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

/// The TDXN document as JSON. Opaque data that came from TDXN is written back unchanged.
pub fn document(s: &Snapshot, generator: &str) -> Res<Value> {
    if let Some(o) = s.objects.iter().find(|o| o.name.contains('/')) {
        return Err(Diagnostic::error("E460", format!("{} is inside a component, which this TDXN export does not cover", o.name)));
    }
    let mut ops = vec![];
    for o in &s.objects {
        let mut m = o.opaque["tdxn"].as_object().cloned().unwrap_or_default();
        m.insert("name".into(), json!(o.name));
        m.insert("type".into(), json!(o.class));
        if let Some(p) = o.position {
            m.insert("position".into(), Value::Array(p.map(number).to_vec()));
        }
        let mut params = Map::new();
        for (k, v) in &o.params {
            params.insert(k.clone(), shorthand(o, k, v)?);
        }
        if !params.is_empty() {
            m.insert("parameters".into(), Value::Object(params));
        }
        if !o.inputs.is_empty() {
            let wire = |w: &Value| match w["out"].as_u64() {
                None if w.is_null() => Value::Null,
                Some(out) if out > 0 => json!({"source": w["src"], "out": out}),
                _ => w["src"].clone(),
            };
            m.insert("inputs".into(), o.inputs.iter().map(wire).collect());
        }
        if let Some(c) = &o.content {
            m.insert("dat_content".into(), json!(c));
            m.insert("dat_content_format".into(), json!("text"));
        }
        ops.push(Value::Object(m));
    }
    let mut d = s.opaque["tdxn"].as_object().cloned().unwrap_or_default();
    let content = ops.iter().any(|o| o.get("dat_content").is_some());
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

/// Reads a TDXN document. Names become synthetic logical ids `PATCH/NAME`.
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
    for op in doc["operators"].as_array().into_iter().flatten() {
        s.objects.push(object(op, &doc["type_defaults"], patch, t)?);
    }
    s.validate()?;
    Ok(s)
}

/// JSON Schema counts 1.0 as an integer, so a float form must not fall back to a default.
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().map(|x| x as u64))
}

fn object(op: &Value, defaults: &Value, patch: &str, t: &Target) -> Res<Object> {
    let name = op["name"].as_str().unwrap_or_default();
    let class = op["type"].as_str().unwrap_or_default();
    let mut merged = op.as_object().cloned().unwrap_or_default();
    // Shared defaults are expanded, so re-export states them on every operator.
    for (k, v) in defaults[class].as_object().into_iter().flatten() {
        if k == "parameters" {
            let own = merged.entry("parameters").or_insert_with(|| json!({}));
            for (p, x) in v.as_object().into_iter().flatten() {
                if own.get(p).is_none() {
                    own[p] = x.clone();
                }
            }
        } else {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let declared = t.catalog.classes.get(class);
    // A program can never contain an operator of an unknown class or with an invalid name, so nothing may claim one.
    let logical_id = (declared.is_some() && valid_name(name)).then(|| format!("{patch}/{name}"));
    let mut o = Object { name: name.into(), class: class.into(), logical_id, ..Object::default() };
    o.position = merged.get("position").and_then(|p| Some([p[0].as_f64()?, p[1].as_f64()?]));
    for (k, v) in merged.get("parameters").and_then(Value::as_object).into_iter().flatten() {
        let mode = |m: &str, e: &str| json!({"mode": m, "expr": e});
        let d = match v {
            Value::String(x) if x.starts_with('=') => mode("expression", &x[1..]),
            Value::String(x) if x.starts_with('~') => mode("bind", &x[1..]),
            Value::Object(x) if x.contains_key("expr") => mode("expression", x["expr"].as_str().unwrap_or_default()),
            Value::Object(x) => mode("bind", x["bind"].as_str().unwrap_or_default()),
            // YAML writers may drop the fraction, so a number takes the kind of its parameter.
            Value::Number(n) => {
                let float = declared.and_then(|c| c.params.get(k)).is_some_and(|p| t.catalog.kind(p) == tdc_schema::schema::ParKind::Float);
                json!({"mode": "constant", "value": if float { json!(n.as_f64()) } else { v.clone() }})
            }
            x => json!({"mode": "constant", "value": x}),
        };
        o.params.insert(k.clone(), d);
    }
    let mut slots: BTreeMap<u64, Value> = BTreeMap::new();
    for (i, w) in merged.get("inputs").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let (slot, wire) = match w {
            Value::String(x) => (i as u64, json!({"src": x, "out": 0})),
            Value::Null => continue,
            w => (whole(&w["index"]).unwrap_or(i as u64), json!({"src": w["source"], "out": whole(&w["out"]).unwrap_or(0)})),
        };
        if slot >= MAX_SLOTS || slots.insert(slot, wire).is_some() {
            return Err(Diagnostic::error("E320", format!("{name} repeats input {slot} or uses an unreasonable index")));
        }
    }
    let width = slots.keys().last().map_or(0, |k| k + 1);
    o.inputs = (0..width).map(|i| slots.remove(&i).unwrap_or(Value::Null)).collect();
    // Tables and unlabelled content stay opaque. Plain text is comparable.
    let content = match merged.get("dat_content") {
        _ if merged.get("dat_content_format").is_some_and(|f| f != "text") => None,
        Some(Value::String(x)) => Some(x.clone()),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")),
        _ => None,
    };
    let rest: Map<String, Value> =
        merged.into_iter().filter(|(k, _)| !(KNOWN.contains(&k.as_str()) || (content.is_some() && k.starts_with("dat_content")))).collect();
    o.content = content;
    if !rest.is_empty() {
        o.opaque = json!({"tdxn": rest});
    }
    Ok(o)
}

/// Strict validation: the document must agree with everything that is known about the target.
/// `read` is the tolerant counterpart, which keeps what it cannot interpret.
pub fn check(doc: &Value, t: &Target) -> Res<()> {
    validate(doc, t).map(|_| ())
}

/// Like `check`, and lists what could not be decided. A hint never rejects a document. Independent of the lowering code.
pub fn validate(doc: &Value, t: &Target) -> Res<Vec<String>> {
    check_schema(doc)?;
    let mut v = Strict { defaults: &doc["type_defaults"], t, open: BTreeSet::new() };
    v.network(&doc["operators"], doc["network_path"].as_str().unwrap_or_default())?;
    Ok(v.open.into_iter().collect())
}

struct Strict<'a> {
    defaults: &'a Value,
    t: &'a Target,
    open: BTreeSet<String>,
}

/// One entry of a connection list: slot, source text and output index.
fn wires(list: &Value) -> Vec<(u64, &str, u64)> {
    let all = list.as_array().into_iter().flatten().enumerate();
    all.filter_map(|(i, w)| {
        let src = w.as_str().or_else(|| w["source"].as_str())?;
        Some((whole(&w["index"]).unwrap_or(i as u64), src, whole(&w["out"]).unwrap_or(0)))
    })
    .collect()
}

/// Names in calls `op('NAME')` that start an expression path.
fn op_calls(e: &str) -> Vec<&str> {
    e.match_indices("op('")
        .filter(|(i, _)| !e[..*i].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .filter_map(|(i, m)| e[i + m.len()..].split_once('\'').map(|x| x.0))
        .collect()
}

impl Strict<'_> {
    fn network(&mut self, ops: &Value, path: &str) -> Res<()> {
        let ops: Vec<&Value> = ops.as_array().into_iter().flatten().collect();
        let fail = |code: &str, n: &str, m: String| Err(Diagnostic::error(code, m).path(&format!("{path}/{n}")));
        // Name to class of all siblings.
        let mut names: BTreeMap<&str, &str> = BTreeMap::new();
        for op in &ops {
            let n = op["name"].as_str().unwrap_or_default();
            if !valid_name(n) || names.insert(n, op["type"].as_str().unwrap_or_default()).is_some() {
                return fail("E202", n, format!("operator name {n:?} is invalid or used twice"));
            }
        }
        for op in &ops {
            let (n, class) = (op["name"].as_str().unwrap_or_default(), op["type"].as_str().unwrap_or_default());
            let known = &self.t.catalog.classes;
            let Some(c) = known.get(class) else {
                let hint = nearest(class, known.keys().map(String::as_str)).map_or(String::new(), |x| format!("; did you mean {x}?"));
                return fail("E301", n, format!("operator class {class} is not in the catalog{hint}"));
            };
            let own = op["parameters"].as_object();
            let shared = self.defaults[class]["parameters"].as_object().into_iter().flatten();
            let shared = shared.filter(|(k, _)| own.is_none_or(|o| !o.contains_key(*k)));
            for (k, v) in own.into_iter().flatten().chain(shared) {
                let Some(p) = c.params.get(k) else { return fail("E302", n, format!("{class} has no parameter `{k}`")) };
                self.parameter(path, n, class, k, p, v, &names)?;
            }
            self.inputs(path, n, class, op, &names)?;
            if op["children"].is_array() {
                self.network(&op["children"], &format!("{path}/{n}"))?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn parameter(&mut self, path: &str, n: &str, class: &str, k: &str, p: &Param, v: &Value, names: &BTreeMap<&str, &str>) -> Res<()> {
        let fail = |code: &str, m: String| Err(Diagnostic::error(code, format!("{class}.{k}: {m}")).path(&format!("{path}/{n}")));
        let kind = self.t.catalog.kind(p);
        let code = match v {
            Value::String(s) if s.starts_with(['=', '~']) => Some((s.starts_with('~'), &s[1..])),
            Value::Object(o) => Some((o.contains_key("bind"), v["expr"].as_str().or(v["bind"].as_str()).unwrap_or_default())),
            _ => None,
        };
        if let Some((bind, text)) = code {
            if text.trim().is_empty() {
                return fail("E210", "the expression is empty".into());
            }
            if kind == ParKind::Pulse {
                return fail("E210", "a pulse cannot be driven by an expression or a bind".into());
            }
            for x in op_calls(text).into_iter().filter(|x| valid_name(x)) {
                let Some(source) = names.get(x) else { return fail("E320", format!("the driver refers to missing operator {x:?}")) };
                // `op('x').par.y` is the only bind form whose target can be read without running Python.
                let target = text.strip_prefix(&format!("op('{x}').par.")).filter(|r| bind && valid_name(r));
                if let (Some(par), Some(c)) = (target, self.t.catalog.classes.get(*source))
                    && !c.params.contains_key(par)
                {
                    self.open.insert(format!("{path}/{n}.{k}: {source} declares no `{par}`; it may be a custom parameter"));
                }
            }
            return Ok(());
        }
        let wrong = |want: &str| Diagnostic::error("E210", format!("{class}.{k} takes {want}, found {v}")).path(&format!("{path}/{n}"));
        let integral = v.as_f64().is_some_and(|x| x.fract() == 0.0);
        match &kind {
            ParKind::Float if !v.is_number() => return Err(wrong("a number")),
            ParKind::Int if !integral => return Err(wrong("a whole number")),
            ParKind::Bool if !v.is_boolean() && !matches!(v.as_f64(), Some(x) if x == 0.0 || x == 1.0) => {
                return Err(wrong("a switch value"));
            }
            ParKind::Pulse if *v != json!(false) && v.as_f64() != Some(0.0) => return Err(wrong("no stored value, because it is a pulse")),
            ParKind::Str | ParKind::Menu | ParKind::OpenMenu | ParKind::Ref(_) if !v.is_string() => return Err(wrong("text")),
            ParKind::Unknown => {
                self.open.insert(format!("{path}/{n}.{k}: the type `{}` is not described", p.ty));
            }
            _ => {}
        }
        if let (Some(m), Some(x)) = (&p.menu, v.as_str())
            && !m.values.iter().any(|y| y == x)
        {
            if m.closed {
                return fail("E313", format!("{x:?} is not in the closed menu {:?}", m.values));
            }
            self.open.insert(format!("{path}/{n}.{k}: {x:?} is not among the menu names known from {}", m.source));
        } else if kind == ParKind::Menu && p.menu.is_none() {
            self.open.insert(format!("{path}/{n}.{k}: the menu names are not known"));
        }
        if let (Some(r), Some(x)) = (&p.range, v.as_f64()) {
            let bound = |i: usize| r.value[i].as_f64();
            if bound(0).is_some_and(|b| x < b) || bound(1).is_some_and(|b| x > b) {
                if r.evidence >= Evidence::Declared {
                    return fail("E313", format!("{x} is outside the range {}", r.value));
                }
                self.open.insert(format!("{path}/{n}.{k}: {x} is outside the range {} that {} mentions", r.value, r.source));
            }
        }
        // Patterns and paths need a running network. A plain name has to be a sibling.
        if let (ParKind::Ref(want), Some(x)) = (&kind, v.as_str().filter(|x| valid_name(x))) {
            let Some(source) = names.get(x) else { return fail("E320", format!("refers to missing operator {x:?}")) };
            if self.t.catalog.classes.contains_key(*source) && !self.t.catalog.is_a(source, want) {
                return fail("E210", format!("takes a {want} operator, {x} is a {source}"));
            }
        }
        Ok(())
    }

    fn inputs(&mut self, path: &str, n: &str, class: &str, op: &Value, names: &BTreeMap<&str, &str>) -> Res<()> {
        let fail = |m: String| Err(Diagnostic::error("E320", m).path(&format!("{path}/{n}")));
        let inputs = if op["inputs"].is_array() { &op["inputs"] } else { &self.defaults[class]["inputs"] };
        for (key, list) in [("inputs", inputs), ("comp_inputs", &op["comp_inputs"])] {
            let mut used = BTreeSet::new();
            for (slot, src, out) in wires(list) {
                if slot >= MAX_SLOTS || !used.insert(slot) {
                    return fail(format!("{key} repeats slot {slot} or uses an unreasonable index"));
                }
                let near = src.strip_prefix(path).and_then(|x| x.strip_prefix('/')).unwrap_or(src);
                let Some(source) = names.get(near) else {
                    if near.contains('/') {
                        self.open.insert(format!("{path}/{n}: input {slot} comes from {src:?} outside this network"));
                        continue;
                    }
                    return fail(format!("{key} refers to missing operator {src:?}"));
                };
                match self.t.adapters.classes.get(*source) {
                    Some(k) if out >= u64::from(k.outputs) => {
                        return fail(format!("{source} {near:?} has {} output(s), output {out} does not exist", k.outputs));
                    }
                    None => drop(self.open.insert(format!("{path}/{near}: the outputs of {source} are not described"))),
                    _ => {}
                }
                let family = self.t.catalog.classes.get(*source).map(|c| c.family.as_str());
                let want = self.t.adapters.classes.get(class).and_then(|k| k.input_family.as_deref());
                if let (Some(want), Some(got), "inputs") = (want, family, key)
                    && want != got
                {
                    return fail(format!("input {slot} of {class} takes a {want}, {near:?} is a {got}"));
                }
            }
            if key == "comp_inputs" {
                continue;
            }
            match self.t.adapters.classes.get(class) {
                Some(k) => {
                    if let (Some(max), Some(last)) = (k.max_inputs, used.last())
                        && *last >= u64::from(max)
                    {
                        return fail(format!("{class} has {max} input(s), slot {last} does not exist"));
                    }
                    if used.len() < usize::from(k.min_inputs) {
                        return fail(format!("{class} needs at least {} input(s), found {}", k.min_inputs, used.len()));
                    }
                }
                None => drop(self.open.insert(format!("{path}/{n}: the inputs of {class} are not described"))),
            }
        }
        Ok(())
    }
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
