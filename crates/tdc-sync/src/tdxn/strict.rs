//! Strict validation of a TDXN document against the catalog. Independent of the lowering code.
use super::{MAX_SLOTS, check_schema, too_far, whole};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::valid_name;
use tdc_schema::resolve::{Fit, Item, Limit, Wires};
use tdc_schema::schema::{Menu, ParKind, Param, Target, nearest};
use tdc_syntax::diag::{Diagnostic, Res};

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

/// The operator at hand and its network.
struct Place<'a> {
    path: &'a str,
    name: &'a str,
    class: &'a str,
    /// Name to class of all siblings.
    names: &'a BTreeMap<&'a str, &'a str>,
    /// Siblings that have a network of their own. What they give comes from an operator in there.
    filled: &'a BTreeSet<&'a str>,
}

impl Place<'_> {
    fn fail<T>(&self, code: &str, m: String) -> Res<T> {
        Err(Diagnostic::error(code, m).path(&format!("{}/{}", self.path, self.name)))
    }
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
        let mut names: BTreeMap<&str, &str> = BTreeMap::new();
        for op in &ops {
            let n = op["name"].as_str().unwrap_or_default();
            if !valid_name(n) || names.insert(n, op["type"].as_str().unwrap_or_default()).is_some() {
                let m = format!("operator name {n:?} is invalid or used twice");
                return Err(Diagnostic::error("E202", m).path(&format!("{path}/{n}")));
            }
        }
        let filled = ops.iter().filter(|o| o["children"].as_array().is_some_and(|c| !c.is_empty()));
        let filled: BTreeSet<&str> = filled.filter_map(|o| o["name"].as_str()).collect();
        for op in &ops {
            let (name, class) = (op["name"].as_str().unwrap_or_default(), op["type"].as_str().unwrap_or_default());
            let at = Place { path, name, class, names: &names, filled: &filled };
            self.parameters(&at, op)?;
            self.inputs(&at, op)?;
            if op["children"].is_array() {
                self.network(&op["children"], &format!("{path}/{name}"))?;
            }
        }
        Ok(())
    }

    fn parameters(&mut self, at: &Place, op: &Value) -> Res<()> {
        let class = at.class;
        let known = &self.t.catalog.classes;
        let Some(c) = known.get(class) else {
            let hint = nearest(class, known.keys().map(String::as_str)).map_or(String::new(), |x| format!("; did you mean {x}?"));
            return at.fail("E301", format!("operator class {class} is not in the catalog{hint}"));
        };
        let own = op["parameters"].as_object();
        let shared = self.defaults[class]["parameters"].as_object().into_iter().flatten();
        let shared = shared.filter(|(k, _)| own.is_none_or(|o| !o.contains_key(*k)));
        for (k, v) in own.into_iter().flatten().chain(shared) {
            let Some(p) = c.params.get(k) else { return at.fail("E302", format!("{class} has no parameter `{k}`")) };
            let kind = self.t.kind(class, k);
            match v {
                Value::String(s) if s.starts_with(['=', '~']) => self.driver(at, k, &kind, s.starts_with('~'), &s[1..])?,
                Value::Object(o) => {
                    let text = v["expr"].as_str().or(v["bind"].as_str()).unwrap_or_default();
                    self.driver(at, k, &kind, o.contains_key("bind"), text)?;
                }
                _ => {
                    self.value(at, k, p, &kind, v)?;
                    self.limits(at, k, p, v)?;
                    self.references(at, k, &kind, v)?;
                }
            }
        }
        Ok(())
    }

    /// Remembers something about a parameter that nobody can decide here.
    fn leave_open(&mut self, at: &Place, k: &str, m: String) {
        self.open.insert(format!("{}/{}.{k}: {m}", at.path, at.name));
    }

    /// An expression, or a bind.
    fn driver(&mut self, at: &Place, k: &str, kind: &ParKind, bind: bool, text: &str) -> Res<()> {
        let fail = |code: &str, m: String| at.fail(code, format!("{}.{k}: {m}", at.class));
        if text.trim().is_empty() {
            return fail("E210", "the expression is empty".into());
        }
        if *kind == ParKind::Pulse {
            return fail("E210", "a pulse cannot be driven by an expression or a bind".into());
        }
        for x in op_calls(text).into_iter().filter(|x| valid_name(x)) {
            let Some(source) = at.names.get(x) else { return fail("E320", format!("the driver refers to missing operator {x:?}")) };
            // `op('x').par.y` is the only bind form whose target can be read without running Python.
            let target = text.strip_prefix(&format!("op('{x}').par.")).filter(|r| bind && valid_name(r));
            if let (Some(par), Some(c)) = (target, self.t.catalog.classes.get(*source))
                && !c.params.contains_key(par)
            {
                self.leave_open(at, k, format!("{source} declares no `{par}`; it may be a custom parameter"));
            }
        }
        Ok(())
    }

    /// The type of a constant.
    fn value(&mut self, at: &Place, k: &str, p: &Param, kind: &ParKind, v: &Value) -> Res<()> {
        match kind.stores(v) {
            Some(true) => return Ok(()),
            Some(false) => {}
            None => {
                self.leave_open(at, k, format!("the type `{}` is not described", p.ty));
                return Ok(());
            }
        }
        let want = match kind {
            ParKind::Float => "a number",
            ParKind::Int => "a whole number",
            ParKind::Bool => "a switch value",
            ParKind::Pulse => "no stored value, because it is a pulse",
            _ => "text",
        };
        at.fail("E210", format!("{}.{k} takes {want}, found {v}", at.class))
    }

    /// The menu and the range of a constant.
    fn limits(&mut self, at: &Place, k: &str, p: &Param, v: &Value) -> Res<()> {
        let fail = |m: String| at.fail("E313", format!("{}.{k}: {m}", at.class));
        if let Some(x) = v.as_str() {
            match self.t.catalog.item(p, x) {
                Item::Free | Item::Listed => {}
                Item::Refused(Menu { numbers: Some(_), .. }) => {
                    return fail(format!("{x:?} is no number, and the items of this menu have no names"));
                }
                Item::Refused(m) => return fail(format!("{x:?} is not in the closed menu {:?}", m.values)),
                Item::Unlisted(m) => self.leave_open(at, k, format!("{x:?} is not among the menu names known from {}", m.source)),
                Item::NoList => self.leave_open(at, k, "the menu names are not known".into()),
            }
        }
        let Some(x) = v.as_f64() else { return Ok(()) };
        match p.limit(x) {
            Limit::Inside => {}
            Limit::Refused(r) => return fail(format!("{x} is outside the range {}", r.value)),
            Limit::Moved(r) | Limit::Mentioned(r) => {
                self.leave_open(at, k, format!("{x} is outside the range {} that {} mentions", r.value, r.source));
            }
        }
        Ok(())
    }

    /// The operators that a constant names. Patterns and paths need a running network. A plain name has to be a sibling.
    fn references(&mut self, at: &Place, k: &str, kind: &ParKind, v: &Value) -> Res<()> {
        let ParKind::Ref(wanted) = kind else { return Ok(()) };
        let fail = |code: &str, m: String| at.fail(code, format!("{}.{k}: {m}", at.class));
        let list = v.as_str().filter(|x| x.split_whitespace().all(valid_name)).unwrap_or_default();
        for x in list.split_whitespace() {
            let Some(source) = at.names.get(x) else { return fail("E320", format!("refers to missing operator {x:?}")) };
            let want = tdc_schema::resolve::any_of(wanted);
            match self.t.fit(at.class, k, source) {
                Fit::No if self.t.catalog.classes.contains_key(*source) => {
                    return fail("E210", format!("takes a {want} operator, {x} is a {source}"));
                }
                Fit::Open => self.leave_open(at, k, format!("takes {want}; whether it takes {source} is not known")),
                _ => {}
            }
        }
        Ok(())
    }

    fn inputs(&mut self, at: &Place, op: &Value) -> Res<()> {
        let class = at.class;
        let inputs = if op["inputs"].is_array() { &op["inputs"] } else { &self.defaults[class]["inputs"] };
        let used = self.connections(at, "inputs", inputs)?;
        let slots = used.last().map_or(0, |last| *last as usize + 1);
        // A component with a network has the connectors that this one gives it.
        let Some(takes) = self.t.takes(class).filter(|_| !at.filled.contains(at.name)) else {
            if at.filled.contains(at.name) || self.t.unsure(class, slots) {
                self.open.insert(format!("{}/{}: the inputs of {class} are not described", at.path, at.name));
            }
            return self.connections(at, "comp_inputs", &op["comp_inputs"]).map(|_| ());
        };
        let m = match takes.wires(used.len(), slots) {
            None => None,
            Some(Wires::Many(most)) => Some(format!("{class} has {most} input(s), slot {} does not exist", slots - 1)),
            Some(Wires::Few(least)) => Some(format!("{class} needs at least {least} input(s), found {}", used.len())),
        };
        match m {
            Some(m) if takes.certain => return at.fail("E320", m),
            Some(m) => drop(self.open.insert(format!("{}/{}: {m}; that is known for {}", at.path, at.name, takes.evidence))),
            None => {}
        }
        self.connections(at, "comp_inputs", &op["comp_inputs"]).map(|_| ())
    }

    /// Checks one list of connections and returns the slots that it fills.
    fn connections(&mut self, at: &Place, key: &str, list: &Value) -> Res<BTreeSet<u64>> {
        let mut used = BTreeSet::new();
        for (slot, src, out) in wires(list) {
            if slot >= MAX_SLOTS {
                return Err(too_far(at.name, slot));
            }
            if !used.insert(slot) {
                return at.fail("E320", format!("{key} repeats slot {slot}"));
            }
            let path = at.path;
            let near = src.strip_prefix(path).and_then(|x| x.strip_prefix('/')).unwrap_or(src);
            let Some(source) = at.names.get(near) else {
                if near.contains('/') {
                    self.open.insert(format!("{path}/{}: input {slot} comes from {src:?} outside this network", at.name));
                    continue;
                }
                return at.fail("E320", format!("{key} refers to missing operator {src:?}"));
            };
            match self.t.outputs(source) {
                Some(n) if out >= u64::from(n) => {
                    return at.fail("E320", format!("{source} {near:?} has {n} output(s), output {out} does not exist"));
                }
                None if out > 0 || !self.t.gives(source) => {
                    self.open.insert(format!("{path}/{near}: the outputs of {source} are not described"));
                }
                _ => {}
            }
            let family = self.t.catalog.classes.get(*source).map(|c| c.family.as_str());
            if family == Some("COMP") && at.filled.contains(near) {
                self.open.insert(format!("{path}/{near}: the network in it decides what output {out} gives"));
                continue;
            }
            if key != "inputs" {
                continue;
            }
            let slot = slot as usize;
            let given = self.t.outlet(source, out as usize).or(family);
            match (self.t.carries_wire(at.class, slot, given), self.t.input_family(at.class, slot), given) {
                (Fit::No, Some(want), Some(got)) => {
                    return at.fail("E320", format!("input {slot} of {} takes a {want}, {near:?} is a {got}", at.class));
                }
                (Fit::Open, ..) if family == Some("COMP") => {
                    self.open.insert(format!("{path}/{near}: the network in it decides what output {out} gives"));
                }
                _ => {}
            }
        }
        Ok(used)
    }
}
