//! Snapshot import to canonical low-level Lisp.
//!
//! One operator becomes one constructor. Original abstractions are not recovered. Everything that the
//! language cannot state stays in the overlay, which holds the whole snapshot, and is named in the report.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_compiler::builtins::NAMES;
use tdc_compiler::native::RESERVED;
use tdc_ir::graph::{EXTERNAL, Fields, valid_name};
use tdc_schema::canon::canonical;
use tdc_schema::schema::{Class, Contract, ParKind, Target};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::expand::SPECIAL;
use tdc_syntax::syntax::quote;
use tdc_types::scalar::Lit;

pub const FORMAT: &str = "tdl.import/1";
/// The graph check stores slot numbers in one byte and reserves the last value.
const MAX_SLOT: usize = 254;
const KEEP: &str = "(keep-observed)";

#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub source: String,
    pub overlay: Value,
    pub report: Vec<String>,
}

enum Par {
    /// Literal that is written at the use.
    Text(String),
    /// Double that F32 cannot hold. It needs a typed top-level definition.
    Wide(String),
    /// Operator reference, by the logical id used in comparisons.
    Ref {
        id: String,
        wanted: String,
    },
    Keep,
}

struct Op<'a> {
    object: &'a Object,
    class: &'a Class,
    contract: Option<&'a Contract>,
    /// Filled slots in order: slot, logical id of the source, source output.
    wires: Vec<(usize, String, u64)>,
    params: BTreeMap<String, Par>,
}

/// Where a logical id leads from inside the generated program.
enum Place<'a> {
    Sibling(usize),
    /// Read-only operator with its class, when that is known.
    External(&'a str, Option<&'a str>),
    /// Identified by the snapshot but not present in the program, so no form can name it exactly.
    Lost(&'a str),
}

struct Importer<'a> {
    snapshot: &'a Snapshot,
    target: &'a Target,
    /// Logical id to operator name.
    names: BTreeMap<String, &'a str>,
    ops: Vec<Op<'a>>,
    index: BTreeMap<&'a str, usize>,
    /// Types of operators outside the program.
    externals: BTreeMap<String, String>,
    report: Vec<String>,
}

pub fn import(s: &Snapshot, module: &str, patch: &str, t: &Target) -> Res<Imported> {
    for (what, name, dots) in [("module", module, true), ("patch", patch, false)] {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || (dots && c == '.');
        let start = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        if !start || !name.chars().all(plain) || SPECIAL.contains(&name) || ["true", "false"].contains(&name) {
            return Err(Diagnostic::error("E103", format!("{name:?} cannot be used as a {what} name")));
        }
    }
    s.validate()?;
    let mut i = Importer {
        snapshot: s,
        target: t,
        names: BTreeMap::new(),
        ops: vec![],
        index: BTreeMap::new(),
        externals: BTreeMap::new(),
        report: vec![],
    };
    i.describe(patch);
    i.collect();
    i.drop_unsupported_wires();
    i.type_externals();
    i.settle_references();
    let source = i.source(module, patch);
    let overlay = json!({"format": FORMAT, "module": module, "patch": patch, "snapshot": s});
    Ok(Imported { source, overlay, report: i.report })
}

/// Restores the snapshot that an import started from.
pub fn reexport(overlay: &Value) -> Res<Snapshot> {
    if overlay["format"] != FORMAT {
        return Err(Diagnostic::error("E701", format!("unsupported import overlay format {}", overlay["format"])));
    }
    let s: Snapshot = serde_json::from_value(overlay["snapshot"].clone())
        .map_err(|e| Diagnostic::error("E701", format!("invalid snapshot in the overlay: {e}")))?;
    s.validate()?;
    Ok(s)
}

/// Families that make sense as the type of an unknown operator.
fn is_family(f: &str) -> bool {
    f == "OP" || tdc_types::types::FAMILIES.contains(&f)
}

fn plain_path(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/')
}

/// Local name of an operator. `-` never occurs in operator names, so renamed binders stay unique.
fn binder(name: &str) -> String {
    let taken = SPECIAL.contains(&name) || NAMES.contains(&name) || ["true", "false"].contains(&name);
    if taken { format!("{name}-op") } else { name.to_string() }
}

/// Prints a constant so that the compiler reads back exactly the observed value.
fn constant(kind: &ParKind, v: &Value) -> Result<Par, &'static str> {
    let text = |v: &Value| match v.as_str() {
        Some(x) if x.starts_with(['=', '~']) => Err("a constant string with this prefix would become code"),
        Some(x) => Ok(Par::Text(quote(x))),
        None => Err("the value does not have the declared type"),
    };
    let float = |v: &Value| {
        let x = v.as_f64().ok_or("the value does not have the declared type")?;
        if canonical(&json!(x)) != canonical(v) {
            return Err("the number has no exact form in the language");
        }
        let narrow = Lit::F32(x as f32);
        let exact = narrow.finite() && (x == 0.0 || x as f32 != 0.0) && narrow.json().as_f64() == Some(x);
        Ok(if exact { Par::Text(format!("{x:?}")) } else { Par::Wide(format!("{x:?}")) })
    };
    let int = |v: &Value| {
        let whole = v.as_f64().filter(|x| x.fract() == 0.0 && x.abs() <= 9007199254740992.0).map(|x| x as i64);
        v.as_i64().or(whole).map(|i| Par::Text(i.to_string())).ok_or("the value is not a 64-bit integer")
    };
    let boolean = |v: &Value| v.as_bool().map(|b| Par::Text(b.to_string())).ok_or("the value does not have the declared type");
    match kind {
        ParKind::Float => float(v),
        ParKind::Int => int(v),
        ParKind::Bool => boolean(v),
        ParKind::Str | ParKind::Menu | ParKind::OpenMenu => text(v),
        ParKind::Pulse => Err("a pulse is an event and has no desired state"),
        ParKind::Ref(_) => Err("the reference names no operator"),
        ParKind::Unknown => match v {
            Value::String(_) => text(v),
            Value::Bool(_) => boolean(v),
            Value::Number(n) if n.is_f64() => float(v),
            Value::Number(_) => int(v),
            _ => Err("the value has no literal form"),
        },
    }
}

/// Strongly connected components. Members and components are ordered by their smallest index.
fn components(edges: &[BTreeSet<usize>]) -> Vec<Vec<usize>> {
    let n = edges.len();
    let mut reverse = vec![vec![]; n];
    for (a, out) in edges.iter().enumerate() {
        out.iter().for_each(|b| reverse[*b].push(a));
    }
    let mut seen = vec![false; n];
    let mut finished = vec![];
    for root in 0..n {
        let mut stack = vec![(root, false)];
        while let Some((v, done)) = stack.pop() {
            if done {
                finished.push(v);
            } else if !std::mem::replace(&mut seen[v], true) {
                stack.push((v, true));
                stack.extend(edges[v].iter().filter(|x| !seen[**x]).map(|x| (*x, false)));
            }
        }
    }
    let mut out = vec![];
    let mut placed = vec![false; n];
    for root in finished.into_iter().rev() {
        let (mut stack, mut members) = (vec![root], vec![]);
        while let Some(v) = stack.pop() {
            if !std::mem::replace(&mut placed[v], true) {
                members.push(v);
                stack.extend(&reverse[v]);
            }
        }
        if !members.is_empty() {
            members.sort_unstable();
            out.push(members);
        }
    }
    out.sort();
    out
}

fn cyclic(c: &[usize], edges: &[BTreeSet<usize>]) -> bool {
    c.len() > 1 || edges[c[0]].contains(&c[0])
}

fn reaches(edges: &[BTreeSet<usize>], from: usize, to: usize) -> bool {
    let mut seen = vec![false; edges.len()];
    let mut stack = vec![from];
    while let Some(v) = stack.pop() {
        if v == to {
            return true;
        }
        if !std::mem::replace(&mut seen[v], true) {
            stack.extend(&edges[v]);
        }
    }
    false
}

impl<'a> Importer<'a> {
    fn note(&mut self, m: String) {
        self.report.push(m);
    }

    /// Facts about the snapshot as a whole.
    fn describe(&mut self, patch: &str) {
        let s = self.snapshot;
        if !s.complete {
            self.note("the snapshot is partial: operators that it does not list may exist".into());
        }
        if s.build != self.target.catalog.build {
            self.note(format!("the snapshot comes from build {}, the catalog describes {}", s.build, self.target.catalog.build));
        }
        if s.platform.as_ref().is_some_and(|p| *p != self.target.catalog.platform) {
            self.note(format!("the snapshot comes from another platform than the catalog, {}", self.target.catalog.target()));
        }
        for (k, _) in s.opaque.as_object().into_iter().flatten().flat_map(|(_, v)| v.as_object().into_iter().flatten()) {
            self.note(format!("network data `{k}` has no language form; kept in the overlay"));
        }
        let ids = s.ids();
        self.names = s.objects.iter().map(|o| (ids[&o.name].clone(), o.name.as_str())).collect();
        let unowned = ids.values().filter(|i| i.starts_with(EXTERNAL)).count();
        if unowned > 0 {
            self.note(format!("{unowned} operators have no confirmed identity; the source manages them only after an explicit adoption"));
        }
        for (id, name) in self.names.clone() {
            if !id.starts_with(EXTERNAL) && id != format!("{patch}/{name}") {
                self.note(format!("{name}: the identity {id} is not expressed; the source calls it {patch}/{name}"));
            }
        }
        if s.objects.iter().any(|o| o.position.is_some()) {
            self.note("operator positions have no language form; kept in the overlay".into());
        }
    }

    fn collect(&mut self) {
        let ids = self.snapshot.ids();
        for o in &self.snapshot.objects {
            for k in o.opaque.as_object().into_iter().flatten().flat_map(|(_, v)| v.as_object().into_iter().flatten()).map(|x| x.0) {
                self.note(format!("{}: `{k}` has no language form; kept in the overlay", o.name));
            }
            if o.opaque.as_object().is_none_or(|m| m.values().any(|v| !v.is_object())) && !o.opaque.is_null() {
                self.note(format!("{}: uninterpreted host data; kept in the overlay", o.name));
            }
            if o.content.is_some() {
                self.note(format!("{}: text content has no language form without a declared asset; kept in the overlay", o.name));
            }
            let Some(class) = self.target.catalog.classes.get(&o.class) else {
                self.note(format!("{}: class {} is not in the catalog; the operator stays in the overlay", o.name, o.class));
                continue;
            };
            if self.target.adapters.code.runs_code(&o.class) {
                self.note(format!(
                    "{}: {} runs user code, which only the `declared` policy accepts; the operator stays in the overlay",
                    o.name, o.class
                ));
                continue;
            }
            if !valid_name(&o.name) {
                self.note(format!("{}: the name is not valid in the language; the operator stays in the overlay", o.name));
                continue;
            }
            let fields = self.snapshot.fields(o, &ids, self.target);
            let wires = (0..o.inputs.len())
                .filter_map(|i| {
                    let w = &fields[&format!("in.{i}")];
                    Some((i, w["src"].as_str()?.to_string(), w["out"].as_u64().unwrap_or(0)))
                })
                .collect();
            let params = self.params(o, class, &fields);
            let contract = self.target.adapters.classes.get(&o.class);
            self.ops.push(Op { object: o, class, contract, wires, params });
        }
        self.reindex();
    }

    fn reindex(&mut self) {
        self.index = self.ops.iter().enumerate().map(|(i, o)| (o.object.name.as_str(), i)).collect();
    }

    fn params(&mut self, o: &Object, class: &Class, fields: &Fields) -> BTreeMap<String, Par> {
        let mut out = BTreeMap::new();
        for k in o.params.keys() {
            let v = &fields[&format!("par.{k}")];
            let Some(p) = class.params.get(k) else {
                self.note(format!("{}.{k}: {} declares no such parameter; kept in the overlay", o.name, o.class));
                continue;
            };
            let kind = self.target.catalog.kind(p);
            let mode = v["mode"].as_str().unwrap_or("opaque");
            let r = match (mode, &kind) {
                ("constant" | "reference", _) if self.target.adapters.code.carries_code(&o.class, k, &kind) => {
                    Err("the parameter holds or selects code")
                }
                ("constant", _) => constant(&kind, &v["value"]),
                ("reference", ParKind::Ref(w)) => {
                    let id = v["target"].as_str().unwrap_or_default();
                    match plain_path(id.strip_prefix(EXTERNAL).unwrap_or("x")) {
                        true => Ok(Par::Ref { id: id.into(), wanted: w.clone() }),
                        false => Err("the value is a pattern, a list or a relative path, not one operator"),
                    }
                }
                ("expression", _) => Err("an expression is host code"),
                ("bind", _) => Err("a bind is host code"),
                ("export", _) => Err("an export belongs to the host"),
                _ => Err("the driver is not interpreted"),
            };
            let par = r.unwrap_or_else(|why| {
                self.keep(&o.name, k, why);
                Par::Keep
            });
            out.insert(k.clone(), par);
        }
        out
    }

    fn keep(&mut self, name: &str, param: &str, why: &str) {
        self.note(format!("{name}.{param}: {why}; {KEEP} in the source, original in the overlay"));
    }

    fn place(&self, id: &'a str) -> Place<'a> {
        let Some(name) = self.names.get(id).copied() else { return Place::External(id.strip_prefix(EXTERNAL).unwrap_or(id), None) };
        if let Some(i) = self.index.get(name) {
            return Place::Sibling(*i);
        }
        if !id.starts_with(EXTERNAL) {
            return Place::Lost(name);
        }
        let class = self.snapshot.object(name).map(|o| o.class.as_str()).filter(|c| self.target.catalog.classes.contains_key(*c));
        Place::External(name, class)
    }

    /// Reason why the wires of an operator cannot be written so that they compile and stay unchanged.
    fn wire_problem(&self, op: &'a Op<'a>) -> Option<String> {
        let filled = op.wires.len();
        if let Some(c) = op.contract
            && filled < c.min_inputs as usize
        {
            return Some(format!("the adapter requires {} wire(s), found {filled}", c.min_inputs));
        }
        for (slot, id, out) in &op.wires {
            if *slot > MAX_SLOT || op.contract.and_then(|c| c.max_inputs).is_some_and(|m| *slot >= m as usize) {
                return Some(format!("input {slot} is outside the slots that the compiler accepts"));
            }
            let class = match self.place(id) {
                Place::Lost(n) => return Some(format!("input {slot} reads {n}, which stays in the overlay")),
                Place::External(n, _) if !plain_path(n) => {
                    return Some(format!("input {slot} reads {n:?}, which is not a plain operator path"));
                }
                Place::External(n, None) if *out > 0 => {
                    return Some(format!("input {slot} reads output {out} of {n}, whose class is unknown"));
                }
                Place::External(_, c) => c,
                Place::Sibling(i) => Some(self.ops[i].object.class.as_str()),
            };
            let outputs = class.and_then(|c| self.target.adapters.classes.get(c)).map(|c| c.outputs as u64);
            if *out > u32::MAX as u64 || outputs.is_some_and(|n| *out >= n) {
                return Some(format!("input {slot} reads output {out}, which the adapter does not describe"));
            }
            let family = class.map(|c| &self.target.catalog.classes[c].family);
            if let (Some(got), Some(want)) = (family, op.contract.and_then(|c| c.input_family.as_ref()))
                && got != want
            {
                return Some(format!("input {slot} joins {got} to {want}"));
            }
        }
        None
    }

    fn remove(&mut self, why: Vec<Option<String>>) {
        for (i, w) in why.iter().enumerate() {
            if let Some(w) = w {
                let line = format!("{}: {w}; the operator stays in the overlay", self.ops[i].object.name);
                self.note(line);
            }
        }
        let mut why = why.into_iter();
        self.ops.retain(|_| why.next().flatten().is_none());
        self.reindex();
    }

    /// Removing one operator can make another one inexpressible, so this runs until nothing changes.
    fn drop_unsupported_wires(&mut self) {
        loop {
            let mut why: Vec<Option<String>> = self.ops.iter().map(|o| self.wire_problem(o)).collect();
            if why.iter().all(Option::is_none) {
                let edges = self.edges(|_, _| false);
                for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
                    c.iter().for_each(|i| why[*i] = Some("its wires form a cycle within one frame".into()));
                }
            }
            if why.iter().all(Option::is_none) {
                return;
            }
            self.remove(why);
        }
    }

    /// Dependencies between operators, source to user: all wires and the selected references.
    fn edges(&self, refs: impl Fn(usize, &str) -> bool) -> Vec<BTreeSet<usize>> {
        let mut out = vec![BTreeSet::new(); self.ops.len()];
        for (i, o) in self.ops.iter().enumerate() {
            for (_, id, _) in &o.wires {
                if let Place::Sibling(from) = self.place(id) {
                    out[from].insert(i);
                }
            }
            for (k, p) in &o.params {
                if let Par::Ref { id, .. } = p
                    && let Place::Sibling(from) = self.place(id)
                    && refs(i, k)
                {
                    out[from].insert(i);
                }
            }
        }
        out
    }

    /// One external name has one type. Wires decide first because a reference can still be kept as observed.
    fn type_externals(&mut self) {
        let mut wired: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut types: BTreeMap<String, String> = BTreeMap::new();
        for o in &self.ops {
            for (_, id, _) in &o.wires {
                match self.place(id) {
                    Place::External(n, Some(c)) => drop(types.insert(n.into(), format!("td/{c}"))),
                    Place::External(n, None) => wired.entry(n.into()).or_default().extend(o.contract.and_then(|c| c.input_family.clone())),
                    _ => {}
                }
            }
        }
        for (n, f) in wired {
            let one = f.first().filter(|_| f.len() == 1);
            // A wire without a declared family leaves the choice to a reference below.
            if !f.is_empty() {
                types.insert(n, one.cloned().unwrap_or_else(|| "OP".into()));
            }
        }
        for o in &self.ops {
            for p in o.params.values() {
                let Par::Ref { id, wanted } = p else { continue };
                match self.place(id) {
                    Place::External(n, Some(c)) => drop(types.insert(n.into(), format!("td/{c}"))),
                    Place::External(n, None) if is_family(wanted) && wanted != "OP" => {
                        types.entry(n.into()).or_insert_with(|| wanted.clone());
                    }
                    _ => {}
                }
            }
        }
        self.externals = types;
    }

    fn external(&self, name: &str) -> String {
        format!("(external {} {})", quote(name), self.externals.get(name).map_or("OP", String::as_str))
    }

    fn demote(&mut self, i: usize, param: &str, why: &str) {
        let name = self.ops[i].object.name.clone();
        self.ops[i].params.insert(param.into(), Par::Keep);
        self.keep(&name, param, why);
    }

    /// Leaves only references that type-check and that do not close a cycle within one frame.
    fn settle_references(&mut self) {
        let refs: Vec<(usize, String)> = self
            .ops
            .iter()
            .enumerate()
            .flat_map(|(i, o)| o.params.iter().filter(|p| matches!(p.1, Par::Ref { .. })).map(move |p| (i, p.0.clone())))
            .collect();
        let mut now = self.edges(|_, _| false);
        for (i, k) in &refs {
            let Par::Ref { id, wanted } = &self.ops[*i].params[k] else { continue };
            let (class, from) = match self.place(id) {
                Place::Sibling(j) => (Some(self.ops[j].object.class.clone()), Some(j)),
                Place::External(_, Some(c)) => (Some(c.to_string()), None),
                Place::External(n, None) => (self.externals.get(n).cloned(), None),
                Place::Lost(_) => {
                    self.demote(*i, k, "the operator that it names stays in the overlay");
                    continue;
                }
            };
            let fits = wanted == "OP" || class.as_ref().is_some_and(|c| c == wanted || self.target.catalog.is_a(c, wanted));
            let delayed = self.ops[*i].contract.is_some_and(|c| c.delayed_params.contains(k));
            if !fits {
                self.demote(*i, k, "the operator that it names is not known to have the declared type");
            } else if let Some(j) = from.filter(|_| !delayed) {
                if reaches(&now, *i, j) {
                    self.demote(*i, k, "the reference closes a cycle that no adapter marks as delayed");
                } else {
                    now[j].insert(*i);
                }
            }
        }
        // `rec` binds outputs by family, so uses that need the concrete class are not available there.
        while let Some((i, k)) = self.unsupported_in_rec() {
            self.demote(i, &k, "a `rec` form cannot express this reference");
        }
    }

    fn unsupported_in_rec(&self) -> Option<(usize, String)> {
        let edges = self.edges(|_, _| true);
        for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
            let member = |id: &str| match self.place_index(id) {
                Some(j) if c.contains(&j) => Some(j),
                _ => None,
            };
            for (i, o) in self.ops.iter().enumerate() {
                for (k, p) in &o.params {
                    if let Par::Ref { id, wanted } = p
                        && let Some(j) = member(id)
                        && wanted != "OP"
                        && *wanted != self.ops[j].class.family
                    {
                        return Some((i, k.clone()));
                    }
                }
            }
            if self.ops.iter().any(|o| o.wires.iter().any(|w| w.2 > 0 && member(&w.1).is_some())) {
                // Opening the cycle keeps the wire, which has no other form.
                return c.iter().find_map(|i| {
                    let k = self.ops[*i].params.iter().find(|p| matches!(p.1, Par::Ref { id, .. } if member(id).is_some()))?;
                    Some((*i, k.0.clone()))
                });
            }
        }
        None
    }

    fn place_index(&self, id: &str) -> Option<usize> {
        self.index.get(self.names.get(id)?).copied()
    }

    fn operand(&self, id: &str) -> String {
        match self.place_index(id) {
            Some(i) => binder(&self.ops[i].object.name),
            None => self.external(self.names.get(id).copied().unwrap_or_else(|| id.strip_prefix(EXTERNAL).unwrap_or(id))),
        }
    }

    fn constructor(&self, o: &Op, resource: bool) -> String {
        let name = &o.object.name;
        let mut s = format!("(td/{} :id {}", o.object.class, quote(name));
        if let Some((last, ..)) = o.wires.last() {
            let slots: Vec<String> = (0..=*last)
                .map(|i| match o.wires.iter().find(|w| w.0 == i) {
                    None => "(none)".into(),
                    Some((_, id, 0)) => self.operand(id),
                    Some((_, id, out)) => format!("(port {} {out})", self.operand(id)),
                })
                .collect();
            let _ = write!(s, " :inputs [{}]", slots.join(" "));
        }
        let mut reserved = vec![];
        for (k, p) in &o.params {
            let v = match p {
                Par::Text(x) => x.clone(),
                Par::Wide(_) => wide_name(name, k),
                Par::Ref { id, .. } => format!("(ref {})", self.operand(id)),
                Par::Keep => KEEP.into(),
            };
            if RESERVED.contains(&k.as_str()) {
                reserved.push(format!(":{k} {v}"));
            } else {
                let _ = write!(s, " :{k} {v}");
            }
        }
        if !reserved.is_empty() {
            let _ = write!(s, " :pars {{{}}}", reserved.join(" "));
        }
        if resource {
            let _ = write!(s, " :resource {}", quote(name));
        }
        s + ")"
    }

    /// Classes with several external writers. The host does not record an order between them.
    fn writers(&mut self) -> BTreeSet<String> {
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for o in self.ops.iter().filter(|o| o.contract.is_some_and(|c| c.effects.iter().any(|e| e == "ExternalWrite"))) {
            *count.entry(&o.object.class).or_default() += 1;
        }
        let many: BTreeSet<String> = count.into_iter().filter(|c| c.1 > 1).map(|c| c.0.to_string()).collect();
        for c in &many {
            self.note(format!(
                "several {c} operators write outside the network; `:resource` treats their targets as distinct, which is not confirmed"
            ));
        }
        many
    }

    fn source(&mut self, module: &str, patch: &str) -> String {
        let writers = self.writers();
        let mut s = format!(
            "(module {module})\n; Imported from an observed network. One form per operator; original abstractions are not recovered.\n"
        );
        for o in &self.ops {
            for (k, p) in &o.params {
                if let Par::Wide(x) = p {
                    let _ = writeln!(s, "(def {} F64 {x})", wide_name(&o.object.name, k));
                }
            }
        }
        let _ = write!(s, "(defpatch {patch} []\n  ");
        if self.ops.is_empty() {
            self.note("no operator could be expressed; the program is empty".into());
            return s + "(outputs :empty true))\n";
        }
        let edges = self.edges(|_, _| true);
        let parts = components(&edges);
        let mut part_of = vec![0; self.ops.len()];
        for (c, members) in parts.iter().enumerate() {
            members.iter().for_each(|i| part_of[*i] = c);
        }
        let users: Vec<BTreeSet<usize>> = parts
            .iter()
            .enumerate()
            .map(|(c, m)| m.iter().flat_map(|i| &edges[*i]).map(|j| part_of[*j]).filter(|d| *d != c).collect())
            .collect();
        let mut waiting = vec![0; parts.len()];
        users.iter().flatten().for_each(|d| waiting[*d] += 1);
        let mut ready: BTreeSet<usize> = (0..parts.len()).filter(|c| waiting[*c] == 0).collect();
        let (mut rows, mut outputs, mut cycles) = (vec![], vec![], 0);
        while let Some(c) = ready.pop_first() {
            let members = &parts[c];
            // Operators without users are the only observable results of a flat network.
            let result = users[c].is_empty().then(|| *members.last().expect("components are not empty"));
            let form = |i: usize| self.constructor(&self.ops[i], writers.contains(&self.ops[i].object.class));
            let local = |i: usize| binder(&self.ops[i].object.name);
            if cyclic(members, &edges) {
                cycles += 1;
                let bound: Vec<String> =
                    members.iter().map(|i| format!("[{} {}] {}", local(*i), self.ops[*i].class.family, form(*i))).collect();
                let used: Vec<usize> =
                    members.iter().copied().filter(|i| Some(*i) == result || edges[*i].iter().any(|j| part_of[*j] != c)).collect();
                let fields: Vec<String> = used.iter().map(|i| format!(":{} {}", self.ops[*i].object.name, local(*i))).collect();
                rows.push(format!("cycle-{cycles} (rec [{}]\n          {{{}}})", bound.join("\n               "), fields.join(" ")));
                rows.extend(used.iter().map(|i| format!("{} (get cycle-{cycles} :{})", local(*i), self.ops[*i].object.name)));
            } else {
                rows.push(format!("{} {}", local(members[0]), form(members[0])));
            }
            outputs.extend(result.map(|i| format!(":{} {}", self.ops[i].object.name, local(i))));
            for d in &users[c] {
                waiting[*d] -= 1;
                if waiting[*d] == 0 {
                    ready.insert(*d);
                }
            }
        }
        let _ = writeln!(s, "(let [{}]\n    (outputs {})))", rows.join("\n        "), outputs.join(" "));
        s
    }
}

/// `.` never occurs in operator names, so these definitions cannot meet a local binder.
fn wide_name(op: &str, param: &str) -> String {
    format!("{op}.{param}")
}
