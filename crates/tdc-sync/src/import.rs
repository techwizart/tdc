//! Snapshot import to canonical low-level Lisp.
//!
//! One operator becomes one constructor, one component with its network one `component` form. Original abstractions are not recovered. Everything that the
//! language cannot state stays in the overlay, which holds the whole snapshot, and is named in the report.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use tdc_backend::snapshot::{Object, Snapshot, local};
use tdc_compiler::builtins::NAMES;
use tdc_compiler::native::RESERVED;
use tdc_ir::graph::{
    CONTROLS, Driver, EMPTY, ENTER, EXTERNAL, FLAG, Fields, Graph, INITIAL, INSIDE, LEAVE, Node, ROOT_NAME, TOX, Wire, folder_of,
    valid_path,
};
use tdc_schema::canon::canonical;
use tdc_schema::resolve::{Contents, Fit};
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
    /// Operator references, by the logical ids used in comparisons. `seen` are the names that the network has there, which inside a
    /// component is the operator at the border.
    Ref {
        ids: Vec<String>,
        seen: Vec<String>,
    },
    Keep,
}

struct Op<'a> {
    object: &'a Object,
    /// A component that the source writes with its network. Its wires are what its connectors get.
    open: bool,
    class: &'a Class,
    contract: Option<&'a Contract>,
    /// Filled slots in order: slot, logical id of the source, source output.
    wires: Vec<(usize, String, u64)>,
    trouble: Option<String>,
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

/// What an attempt found out about components. The import starts again with it, until the program makes the same network.
#[derive(Clone, Default)]
struct Learned {
    /// Components that are not taken apart, with the reason.
    closed: BTreeMap<String, String>,
    /// Components whose connectors the source has to list.
    listed: BTreeSet<String>,
    /// Operator, parameter and reason, for references that would come out different.
    kept: BTreeMap<(String, String), &'static str>,
}

struct Importer<'a> {
    snapshot: &'a Snapshot,
    target: &'a Target,
    patch: &'a str,
    learned: Learned,
    /// Components that the source takes apart.
    open: BTreeSet<&'a str>,
    /// In and Out operators that the compiler makes, by component, side and connector.
    borders: BTreeMap<(&'a str, &'static str, usize), &'a str>,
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
    let mut learned = Learned::default();
    let (i, source) = loop {
        let mut i = Importer {
            snapshot: s,
            target: t,
            patch,
            learned,
            open: BTreeSet::new(),
            borders: BTreeMap::new(),
            names: BTreeMap::new(),
            ops: vec![],
            index: BTreeMap::new(),
            externals: BTreeMap::new(),
            report: vec![],
        };
        i.take_apart();
        i.describe();
        i.collect();
        // Every new round closes a component, lists its connectors or keeps a parameter, so the rounds come to an end.
        if i.drop_unsupported_wires() {
            i.type_externals();
            i.settle_references();
            if i.rehearse() {
                let source = i.source(module, patch);
                if !refusal(&source, patch, t, &s.root).is_some_and(|d| i.learn(&d)) {
                    break (i, source);
                }
            }
        }
        learned = i.learned;
    };
    let overlay = json!({"format": FORMAT, "module": module, "patch": patch, "snapshot": s});
    Ok(Imported { source, overlay, report: i.report })
}

/// Why the compiler does not take the source. A network can hold values that a program must not have, such as a negative number of copies.
fn refusal(source: &str, patch: &str, t: &Target, root: &str) -> Option<Box<Diagnostic>> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = tdc_backend::lower::Policy { level: tdc_backend::lower::Level::Native, rules: vec![], assets: &assets };
    let budget = tdc_syntax::expand::Budget::default();
    let job = tdc_compiler::compiler::Job { file: "imported.tdl", text: source, sources: &libs, patch, target: t, budget, strict: false };
    job.native(&policy, root).err()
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
        ParKind::Ref(_) if v.as_str().is_some_and(tdc_schema::resolve::is_pattern) => text(v),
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

fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The innermost network in which both names stand.
fn common<'x>(a: &'x str, b: &str) -> &'x str {
    let (mut home, mut at) = ("", 0);
    for (p, q) in folder_of(a).split('/').zip(folder_of(b).split('/')) {
        if p != q || p.is_empty() {
            break;
        }
        at += p.len();
        home = &a[..at];
        at += 1;
    }
    home
}

impl<'a> Importer<'a> {
    fn note(&mut self, m: String) {
        self.report.push(m);
    }

    /// Facts about the snapshot as a whole.
    fn describe(&mut self) {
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
            let ours = self.program_id(name);
            // The compiler names the operators at the border of a component itself.
            if !id.starts_with(EXTERNAL) && id != ours && !self.is_border(name) {
                self.note(format!("{name}: the identity {id} is not expressed; the source calls it {ours}"));
            }
        }
        if s.objects.iter().any(|o| o.position.is_some()) {
            self.note("operator positions have no language form; kept in the overlay".into());
        }
    }

    fn collect(&mut self) {
        let ids = self.snapshot.ids();
        for o in &self.snapshot.objects {
            if o.name == ROOT_NAME {
                if o.params.contains_key(CONTROLS) && self.controls(o).is_none() {
                    self.note("the controls of the project component have no language form; kept in the overlay".into());
                }
                continue;
            }
            if self.is_border(&o.name) {
                self.describe_border(o);
                continue;
            }
            for k in o.opaque.as_object().into_iter().flatten().flat_map(|(_, v)| v.as_object().into_iter().flatten()).map(|x| x.0) {
                self.note(format!("{}: `{k}` has no language form; kept in the overlay", o.name));
            }
            // Bypass and lock are switches, which the source can say.
            let switches = !o.flags.is_empty() && o.opaque.as_object().is_some_and(|m| m.keys().all(|k| k == "flags"));
            if switches {
            } else if o.opaque.as_object().is_none_or(|m| m.values().any(|v| !v.is_object())) && !o.opaque.is_null() {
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
            if o.name.contains('/') && !self.open.contains(folder_of(&o.name)) {
                self.note(format!("{}: stands in a component that is not taken apart; the operator stays in the overlay", o.name));
                continue;
            }
            let open = self.open.contains(o.name.as_str());
            if let Some(why) = self.learned.closed.get(&o.name).cloned() {
                self.note(format!("{}: its network is not taken apart, because {why}", o.name));
            }
            if open && o.params.contains_key(CONTROLS) && self.controls(o).is_none() {
                self.note(format!("{}: its controls have no language form; kept in the overlay", o.name));
            }
            if o.params.get(INITIAL).is_some_and(|v| v["value"] != EMPTY) {
                self.note(format!("{}: `:initial :empty` does not hold there any more; not in the source", o.name));
            }
            if !valid_path(&o.name) {
                self.note(format!("{}: the name is not valid in the language; the operator stays in the overlay", o.name));
                continue;
            }
            let fields = self.snapshot.fields(o, &ids, self.target);
            let mut trouble = None;
            let mut wires = vec![];
            for (i, w) in o.inputs.iter().enumerate() {
                let Some(src) = w["src"].as_str() else { continue };
                let near = local(src, &self.snapshot.root);
                match self.real(near, w["out"].as_u64().unwrap_or(0)) {
                    Some((name, out)) => {
                        // An operator that the snapshot does not list keeps the path with which it is named.
                        let far = if name == near { src } else { name };
                        wires.push((i, ids.get(name).cloned().unwrap_or_else(|| format!("{EXTERNAL}{far}")), out));
                    }
                    None => trouble = Some(format!("input {i} reads a connector of {src} that has nothing behind it")),
                }
            }
            let params = self.params(o, class, &fields);
            let contract = self.target.adapters.classes.get(&o.class);
            self.ops.push(Op { object: o, open, class, contract, wires, trouble, params });
        }
        self.reindex();
    }

    fn reindex(&mut self) {
        self.index = self.ops.iter().enumerate().map(|(i, o)| (o.object.name.as_str(), i)).collect();
    }

    fn params(&mut self, o: &Object, class: &Class, fields: &Fields) -> BTreeMap<String, Par> {
        let mut out = BTreeMap::new();
        for k in o.params.keys().filter(|k| !k.starts_with(FLAG) && ![TOX, CONTROLS, INITIAL].contains(&k.as_str())) {
            let v = &fields[&format!("par.{k}")];
            if !class.params.contains_key(k) {
                self.note(format!("{}.{k}: {} declares no such parameter; kept in the overlay", o.name, o.class));
                continue;
            }
            let kind = self.target.kind(&o.class, k);
            let mode = v["mode"].as_str().unwrap_or("opaque");
            let empty = mode == "default" || mode == "constant" && v["value"].as_str().is_some_and(|x| x.trim().is_empty());
            let r = match (mode, &kind) {
                // What stands there stays. A program that names such a file needs an approval and a policy that allows it.
                _ if !empty && self.target.loads(&o.class, k) => Err("TouchDesigner loads the file that it names"),
                ("constant" | "reference", _) if self.target.adapters.code.carries_code(&o.class, k, &kind) => {
                    Err("the parameter holds or selects code")
                }
                ("constant", _) => constant(&kind, &v["value"]),
                ("reference", ParKind::Ref(_)) => {
                    let id = v["target"].as_str().unwrap_or_default();
                    match plain_path(id.strip_prefix(EXTERNAL).unwrap_or("x")) {
                        true => Ok(self.reference(vec![id.into()])),
                        false => Err("the value is a pattern, a list or a relative path, not one operator"),
                    }
                }
                ("references", ParKind::Ref(_)) => {
                    let ids: Vec<String> =
                        v["targets"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
                    match ids.iter().all(|id| plain_path(id.strip_prefix(EXTERNAL).unwrap_or("x"))) {
                        true => Ok(self.reference(ids)),
                        false => Err("the list holds a relative path"),
                    }
                }
                ("expression", _) => Err("an expression is host code"),
                ("bind", _) => Err("a bind is host code"),
                ("export", _) => Err("an export belongs to the host"),
                _ => Err("the driver is not interpreted"),
            };
            let r = match self.learned.kept.get(&(o.name.clone(), k.clone())) {
                Some(why) if r.is_ok() => Err(*why),
                _ => r,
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
        // An operator in a component has no name outside of it.
        if !id.starts_with(EXTERNAL) || name.contains('/') {
            return Place::Lost(name);
        }
        let class = self.snapshot.object(name).map(|o| o.class.as_str()).filter(|c| self.target.catalog.classes.contains_key(*c));
        Place::External(name, class)
    }

    /// Reason why the wires of an operator cannot be written so that they compile and stay unchanged.
    fn wire_problem(&self, op: &'a Op<'a>) -> Option<String> {
        if op.trouble.is_some() {
            return op.trouble.clone();
        }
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
            let family = class.and_then(|c| self.target.outlet(c, *out as usize));
            let want = self.target.inlet(&op.object.class, *slot).or(op.contract.and_then(|c| c.input_family.as_deref()));
            if let (Some(got), Some(want)) = (family, want)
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

    /// Removing one operator can make another one inexpressible, so this runs until nothing changes. False if a component turned out to be one
    /// that cannot be taken apart, which starts the import again.
    fn drop_unsupported_wires(&mut self) -> bool {
        loop {
            let mut why: Vec<Option<String>> = self.ops.iter().map(|o| self.wire_problem(o)).collect();
            let mut whole = true;
            if why.iter().all(Option::is_none) {
                let edges = self.edges(|_, _| false);
                for c in components(&edges).iter().filter(|c| cyclic(c, &edges)) {
                    let boxes = c.iter().any(|i| self.ops[*i].open);
                    for i in c.iter().filter(|i| !boxes || self.ops[**i].open) {
                        why[*i] = Some(match boxes {
                            true => "operators in it and around it need each other within one frame".into(),
                            false => "its wires form a cycle within one frame".into(),
                        });
                    }
                }
            }
            for (o, w) in self.ops.iter().zip(&why) {
                if let Some(w) = w.as_ref().filter(|_| o.open) {
                    self.learned.closed.insert(o.object.name.clone(), w.clone());
                    whole = false;
                }
            }
            if !whole || why.iter().all(Option::is_none) {
                return whole;
            }
            self.remove(why);
        }
    }

    /// The two operators or components in one network through which `b` depends on `a`. `None` between a component and what is in it.
    fn meet(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let (x, y) = (self.ops[a].object.name.as_str(), self.ops[b].object.name.as_str());
        let mut at = 0;
        for (p, q) in x.split('/').zip(y.split('/')) {
            if p != q {
                return Some((*self.index.get(&x[..at + p.len()])?, *self.index.get(&y[..at + q.len()])?));
            }
            at += p.len() + 1;
        }
        (a == b && !self.ops[a].open).then_some((a, b))
    }

    /// Dependencies within each network, source to user: all wires and the selected references. A component stands for everything in it,
    /// because the source writes it as one value.
    fn edges(&self, refs: impl Fn(usize, &str) -> bool) -> Vec<BTreeSet<usize>> {
        let mut out = vec![BTreeSet::new(); self.ops.len()];
        let mut join = |from: usize, to: usize| {
            if let Some((from, to)) = self.meet(from, to) {
                out[from].insert(to);
            }
        };
        for (i, o) in self.ops.iter().enumerate() {
            for (_, id, _) in &o.wires {
                if let Place::Sibling(from) = self.place(id) {
                    join(from, i);
                }
            }
            for (k, p) in &o.params {
                let Par::Ref { ids, .. } = p else { continue };
                for id in ids.iter().filter(|_| refs(i, k)) {
                    if let Place::Sibling(from) = self.place(id) {
                        join(from, i);
                    }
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
            for (k, p) in &o.params {
                let Par::Ref { ids, .. } = p else { continue };
                // A parameter that takes several families says nothing about the one at hand.
                let ParKind::Ref(wanted) = self.target.kind(&o.object.class, k) else { continue };
                for id in ids {
                    match self.place(id) {
                        Place::External(n, Some(c)) => drop(types.insert(n.into(), format!("td/{c}"))),
                        Place::External(n, None) => {
                            if let [one] = &wanted[..]
                                && is_family(one)
                                && one != "OP"
                            {
                                types.entry(n.into()).or_insert_with(|| one.clone());
                            }
                        }
                        _ => {}
                    }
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
            let Par::Ref { ids, .. } = &self.ops[*i].params[k] else { continue };
            for id in ids.clone() {
                let (class, from) = match self.place(&id) {
                    Place::Sibling(j) => (Some(self.ops[j].object.class.clone()), Some(j)),
                    Place::External(_, Some(c)) => (Some(c.to_string()), None),
                    Place::External(n, None) => (self.externals.get(n).cloned(), None),
                    Place::Lost(_) => {
                        self.demote(*i, k, "an operator that it names stays in the overlay");
                        break;
                    }
                };
                let fits = self.target.fit(&self.ops[*i].object.class, k, class.as_deref().unwrap_or("OP")) != Fit::No;
                let delayed = self.ops[*i].contract.is_some_and(|c| c.delayed_params.contains(k));
                if !fits {
                    self.demote(*i, k, "an operator that it names is not known to have the declared type");
                    break;
                } else if from.is_some_and(|j| j == *i && self.ops[j].open) {
                    self.demote(*i, k, "a component cannot name itself in its own parameters");
                    break;
                } else if from.is_some_and(|j| self.holds(*i, j)) {
                    self.demote(*i, k, "a parameter of a component cannot name an operator in it");
                    break;
                } else if let Some((j, i2)) = from.filter(|_| !delayed).and_then(|j| self.meet(j, *i)) {
                    if reaches(&now, i2, j) {
                        self.demote(*i, k, "the reference closes a cycle that no adapter marks as delayed");
                        break;
                    }
                    now[j].insert(i2);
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
            // `rec` binds operators, not components.
            if c.iter().any(|i| self.ops[*i].open) {
                let inside = |i: usize, id: &str| {
                    let ends = self.place_index(id).and_then(|j| self.meet(j, i));
                    ends.is_some_and(|(a, b)| c.contains(&a) && c.contains(&b))
                };
                let refs = |only: bool| {
                    self.ops.iter().enumerate().find_map(|(i, o)| {
                        let delayed = |k: &String| o.contract.is_some_and(|c| c.delayed_params.contains(k));
                        let hit = |p: &(&String, &Par)| {
                            matches!(p.1, Par::Ref { ids, .. } if (delayed(p.0) || !only) && ids.iter().any(|id| inside(i, id)))
                        };
                        Some((i, o.params.iter().find(hit)?.0.clone()))
                    })
                };
                return refs(true).or_else(|| refs(false));
            }
            let member = |id: &str| match self.place_index(id) {
                Some(j) if c.contains(&j) => Some(j),
                _ => None,
            };
            for (i, o) in self.ops.iter().enumerate() {
                for (k, p) in &o.params {
                    let general = |j: usize| self.target.fit(&o.object.class, k, &self.ops[j].class.family) == Fit::No;
                    if let Par::Ref { ids, .. } = p
                        && ids.iter().filter_map(|id| member(id)).any(general)
                    {
                        return Some((i, k.clone()));
                    }
                }
            }
            if self.ops.iter().any(|o| o.wires.iter().any(|w| w.2 > 0 && member(&w.1).is_some())) {
                // Opening the cycle keeps the wire, which has no other form.
                return c.iter().find_map(|i| {
                    let k = self.ops[*i]
                        .params
                        .iter()
                        .find(|p| matches!(p.1, Par::Ref { ids, .. } if ids.iter().any(|id| member(id).is_some())))?;
                    Some((*i, k.0.clone()))
                });
            }
        }
        None
    }

    fn place_index(&self, id: &str) -> Option<usize> {
        self.index.get(self.names.get(id)?).copied()
    }

    /// Whether `i` is a component around `j`.
    fn holds(&self, i: usize, j: usize) -> bool {
        self.ops[j].object.name.strip_prefix(self.ops[i].object.name.as_str()).is_some_and(|r| r.starts_with('/'))
    }

    /// How the operator `reader` names another one. Names of the networks around are visible; what is in a component comes out of its record.
    fn operand(&self, id: &str, reader: usize) -> String {
        match self.place_index(id) {
            Some(i) if self.ops[i].open && self.holds(i, reader) => self.itself(i),
            Some(i) => {
                let (name, at) = (self.ops[i].object.name.as_str(), self.ops[reader].object.name.as_str());
                self.reach(i, common(name, at))
            }
            None => self.external(self.names.get(id).copied().unwrap_or_else(|| id.strip_prefix(EXTERNAL).unwrap_or(id))),
        }
    }

    /// Switches that a program manages already, and those that change a result.
    fn flags(&self, o: &Object) -> Vec<String> {
        let one = |f: &tdc_schema::resolve::Flag| {
            let managed = o.params.get(&format!("{}{}", tdc_ir::graph::FLAG, f.attribute)).and_then(|v| v["value"].as_bool());
            let v = managed.or_else(|| o.flags.get(&f.attribute).copied().filter(|v| self.target.chosen(&o.class, f, *v)))?;
            (self.target.has_flag(&o.class, f) != Fit::No).then(|| format!(":{} {v}", f.name))
        };
        self.target.flags().iter().filter_map(one).collect()
    }

    fn constructor(&self, i: usize, resource: bool, pad: usize) -> String {
        let o = &self.ops[i];
        let name = &o.object.name;
        let id = quote(leaf(name));
        let mut s = match o.open {
            false => format!("(td/{} :id {id}", o.object.class),
            true => format!("(component :id {id}"),
        };
        if o.open {
            if self.target.adapters.lowering.get("component").is_none_or(|r| r.class != o.object.class) {
                let _ = write!(s, " :class {}", o.object.class);
            }
            if self.names_itself(i) {
                let _ = write!(s, " :as {}", self.itself(i));
            }
        }
        if let Some((last, ..)) = o.wires.last().filter(|_| !o.open || self.learned.listed.contains(name)) {
            let slots: Vec<String> = (0..=*last)
                .map(|slot| match o.wires.iter().find(|w| w.0 == slot) {
                    None => "(none)".into(),
                    Some((_, id, 0)) => self.operand(id, i),
                    Some((_, id, out)) => format!("(port {} {out})", self.operand(id, i)),
                })
                .collect();
            let _ = write!(s, " :inputs [{}]", slots.join(" "));
        }
        let mut reserved = vec![];
        for (k, p) in &o.params {
            let v = match p {
                Par::Text(x) => x.clone(),
                Par::Wide(_) => wide_name(name, k),
                Par::Ref { ids, .. } => {
                    let all: Vec<String> = ids.iter().map(|id| format!("(ref {})", self.operand(id, i))).collect();
                    if all.len() == 1 { all.concat() } else { format!("[{}]", all.join(" ")) }
                }
                Par::Keep => KEEP.into(),
            };
            if RESERVED.contains(&k.as_str()) || o.open && ["class", "as", "initial", "flags"].contains(&k.as_str()) {
                reserved.push(format!(":{k} {v}"));
            } else {
                let _ = write!(s, " :{k} {v}");
            }
        }
        if !reserved.is_empty() {
            let _ = write!(s, " :pars {{{}}}", reserved.join(" "));
        }
        let flags = self.flags(o.object);
        if !flags.is_empty() {
            let _ = write!(s, " :flags {{{}}}", flags.join(" "));
        }
        if o.open {
            if o.object.params.get(INITIAL).is_some_and(|v| v["value"] == EMPTY) {
                s += " :initial :empty";
            }
            if let Some(c) = self.controls(o.object) {
                let _ = write!(s, " {c}");
            }
            let (mut rows, results) = self.network(name, &self.several_writers(), pad + 8);
            let mut fields: Vec<usize> = self.exposed(i);
            if fields.is_empty() {
                fields.extend(results.last());
            }
            let fields: Vec<String> = fields.iter().map(|j| format!(":{} {}", self.key(*j, name), self.reach(*j, name))).collect();
            let gap = " ".repeat(pad);
            let record = format!("{{{}}}", fields.join(" "));
            return match rows.pop() {
                None => format!("{s}\n{gap}  {record})"),
                Some(last) => {
                    rows.push(last);
                    let between = format!("\n{gap}        ");
                    format!("{s}\n{gap}  (let [{}]\n{gap}    {record}))", rows.join(&between))
                }
            };
        }
        if resource {
            let _ = write!(s, " :resource {}", quote(name));
        }
        s + ")"
    }

    /// Classes with several external writers. The host does not record an order between them.
    fn writers(&mut self) -> BTreeSet<String> {
        let many = self.several_writers();
        for c in &many {
            self.note(format!(
                "several {c} operators write outside the network; `:resource` treats their targets as distinct, which is not confirmed"
            ));
        }
        many
    }

    fn several_writers(&self) -> BTreeSet<String> {
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for o in self.ops.iter().filter(|o| o.contract.is_some_and(|c| c.effects.iter().any(|e| e == "ExternalWrite"))) {
            *count.entry(&o.object.class).or_default() += 1;
        }
        count.into_iter().filter(|c| c.1 > 1).map(|c| c.0.to_string()).collect()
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
        let top = self.snapshot.object(ROOT_NAME).and_then(|o| self.controls(o));
        let _ = write!(s, "(defpatch {patch} []\n  ");
        if let Some(c) = &top {
            let _ = write!(s, "(component {c}\n  ");
        }
        let end = if top.is_some() { "))\n" } else { ")\n" };
        if self.ops.is_empty() {
            self.note("no operator could be expressed; the program is empty".into());
            return s + "(outputs :empty true)" + end;
        }
        let (rows, results) = self.network("", &writers, 8);
        let mut outputs = vec![];
        for i in results {
            self.shown(i, &mut outputs);
        }
        let outputs: Vec<String> = match outputs.is_empty() {
            true => vec![":empty true".into()],
            false => outputs.iter().map(|i| format!(":{} {}", self.key(*i, ""), self.reach(*i, ""))).collect(),
        };
        let _ = write!(s, "(let [{}]\n    (outputs {}))", rows.join("\n        "), outputs.join(" "));
        s + end
    }

    /// Members of one network in an order in which every operator stands after what it reads: groups of operators that need each other, and
    /// whether anything reads a group.
    fn sorted(&self, home: &str) -> Vec<(Vec<usize>, bool)> {
        let edges = self.edges(|_, _| true);
        let here = |i: usize| folder_of(&self.ops[i].object.name) == home;
        let parts: Vec<Vec<usize>> = components(&edges).into_iter().filter(|m| here(m[0])).collect();
        let part_of: BTreeMap<usize, usize> = parts.iter().enumerate().flat_map(|(c, m)| m.iter().map(move |i| (*i, c))).collect();
        let users: Vec<BTreeSet<usize>> = parts
            .iter()
            .enumerate()
            .map(|(c, m)| m.iter().flat_map(|i| &edges[*i]).filter_map(|j| part_of.get(j).copied()).filter(|d| *d != c).collect())
            .collect();
        let mut waiting = vec![0; parts.len()];
        users.iter().flatten().for_each(|d| waiting[*d] += 1);
        let mut ready: BTreeSet<usize> = (0..parts.len()).filter(|c| waiting[*c] == 0).collect();
        let mut out = vec![];
        while let Some(c) = ready.pop_first() {
            out.push((parts[c].clone(), !users[c].is_empty()));
            for d in &users[c] {
                waiting[*d] -= 1;
                if waiting[*d] == 0 {
                    ready.insert(*d);
                }
            }
        }
        out
    }

    /// Bindings of one network, and its operators that nothing in it reads: the only observable results.
    fn network(&self, home: &str, writers: &BTreeSet<String>, pad: usize) -> (Vec<String>, Vec<usize>) {
        let edges = self.edges(|_, _| true);
        let (mut rows, mut results, mut cycles) = (vec![], vec![], 0);
        for (members, read) in self.sorted(home) {
            let result = (!read).then(|| *members.last().expect("components are not empty"));
            let form = |i: usize| self.constructor(i, writers.contains(&self.ops[i].object.class), pad);
            let local = |i: usize| self.binder(i);
            if cyclic(&members, &edges) {
                cycles += 1;
                let gap = " ".repeat(pad);
                // Inside a component the name of the group must differ from one around it.
                let group = match home {
                    "" => format!("cycle-{cycles}"),
                    h => format!("cycle-{}-{cycles}", h.replace('/', "--")),
                };
                let bound: Vec<String> =
                    members.iter().map(|i| format!("[{} {}] {}", local(*i), self.ops[*i].class.family, form(*i))).collect();
                let outside = |i: &usize| edges[*i].iter().any(|j| !members.contains(j));
                let shown = self.exposed_from(home);
                let used: Vec<usize> = members.iter().copied().filter(|i| Some(*i) == result || outside(i) || shown.contains(i)).collect();
                let name = |i: &usize| leaf(&self.ops[*i].object.name);
                let fields: Vec<String> = used.iter().map(|i| format!(":{} {}", name(i), local(*i))).collect();
                rows.push(format!("{group} (rec [{}]\n{gap}  {{{}}})", bound.join(&format!("\n{gap}       ")), fields.join(" ")));
                rows.extend(used.iter().map(|i| format!("{} (get {group} :{})", local(*i), name(i))));
            } else {
                rows.push(format!("{} {}", local(members[0]), form(members[0])));
            }
            results.extend(result);
        }
        (rows, results)
    }

    /// Results of the patch: an operator itself, for a component what it gives.
    fn shown(&self, i: usize, out: &mut Vec<usize>) {
        if !self.ops[i].open {
            out.push(i);
            return;
        }
        for (members, read) in self.sorted(&self.ops[i].object.name) {
            if !read {
                self.shown(*members.last().expect("components are not empty"), out);
            }
        }
    }

    /// Operators in a component that something outside of it names, in the order of the snapshot.
    fn exposed_from(&self, home: &str) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        if home.is_empty() {
            return out;
        }
        let within = |i: usize| self.ops[i].object.name.strip_prefix(home).is_some_and(|r| r.starts_with('/'));
        for (i, o) in self.ops.iter().enumerate().filter(|x| !within(x.0)) {
            // Connectors that the source does not list follow from what the body reads.
            let wires = o.wires.iter().filter(|_| !o.open || self.learned.listed.contains(&o.object.name)).map(|w| &w.1);
            let refs = o.params.values().flat_map(|p| if let Par::Ref { ids, .. } = p { &ids[..] } else { &[] });
            out.extend(wires.chain(refs).filter_map(|id| self.place_index(id)).filter(|j| within(*j) && !self.holds(i, *j)));
        }
        let mut shown = vec![];
        for (members, read) in self.sorted("") {
            if !read {
                self.shown(*members.last().expect("components are not empty"), &mut shown);
            }
        }
        out.extend(shown.into_iter().filter(|j| within(*j)));
        out
    }

    fn exposed(&self, i: usize) -> Vec<usize> {
        self.exposed_from(&self.ops[i].object.name).into_iter().collect()
    }

    /// Name of the field with which the network `home` gives an operator that stands deeper in it.
    fn key(&self, i: usize, home: &str) -> String {
        let name = self.ops[i].object.name.as_str();
        let rel = if home.is_empty() { name } else { &name[home.len() + 1..] };
        rel.replace('/', "--")
    }

    /// An operator as the network `home` names it, which stands around or directly at the way to it.
    fn reach(&self, i: usize, home: &str) -> String {
        let name = self.ops[i].object.name.as_str();
        let from = if home.is_empty() { 0 } else { home.len() + 1 };
        match name[from..].find('/').and_then(|k| Some((&name[..from + k], *self.index.get(&name[..from + k])?))) {
            None => self.binder(i),
            Some((c, at)) => format!("(get {} :{})", self.binder(at), self.key(i, c)),
        }
    }

    /// Local name of an operator. The leaf of its name, or the whole path where another operator has the same leaf. `-` never occurs in names
    /// of operators, so none of the forms can meet another one.
    fn binder(&self, i: usize) -> String {
        let name = self.ops[i].object.name.as_str();
        let own = leaf(name);
        if !name.contains('/') || self.ops.iter().filter(|o| leaf(&o.object.name) == own).count() == 1 {
            return binder(own);
        }
        name.replace('/', "--")
    }

    fn itself(&self, i: usize) -> String {
        format!("{}-self", self.binder(i))
    }

    fn names_itself(&self, i: usize) -> bool {
        self.ops.iter().enumerate().filter(|(j, _)| self.holds(i, *j)).any(|(_, o)| {
            o.params.values().any(|p| matches!(p, Par::Ref { ids, .. } if ids.iter().any(|id| self.place_index(id) == Some(i))))
        })
    }

    /// Controls of a component in the form of the language.
    fn controls(&self, o: &Object) -> Option<String> {
        let text = o.params.get(CONTROLS)?["value"].as_str()?;
        let taken = |n: &str| {
            let own = |i: usize| self.binder(i) == n || leaf(&self.ops[i].object.name) == n;
            SPECIAL.contains(&n) || NAMES.contains(&n) || ["true", "false"].contains(&n) || (0..self.ops.len()).any(own)
        };
        tdc_compiler::controls::print(text, &taken)
    }

    // ---- components

    /// Decides which components the source writes with their network, and which operators at their borders the compiler makes itself.
    fn take_apart(&mut self) {
        let s = self.snapshot;
        let mut all: Vec<&Object> = s.objects.iter().filter(|o| o.name != ROOT_NAME).collect();
        all.sort_by_key(|o| o.name.matches('/').count());
        let holds: BTreeSet<&str> = all.iter().map(|o| folder_of(&o.name)).collect();
        for o in &all {
            let ours =
                o.params.contains_key(CONTROLS) || o.params.contains_key(INITIAL) || s.by_logical(o).is_some_and(|i| i.ends_with("/@"));
            if !holds.contains(o.name.as_str()) && !ours {
                continue;
            }
            let up = folder_of(&o.name);
            if !up.is_empty() && !self.open.contains(up) || !valid_path(&o.name) || self.learned.closed.contains_key(&o.name) {
                continue;
            }
            let t = self.target;
            let why = match t.catalog.classes.get(&o.class) {
                None => continue,
                Some(c) if c.family != "COMP" => "its class is no component",
                Some(_) if t.adapters.code.runs_code(&o.class) => continue,
                Some(_) if t.tox(&o.class).is_some() => "its network belongs to a file",
                Some(_) if t.contents(&o.class).is_some_and(|k| k.contents == Contents::Own) => "TouchDesigner decides what is in it",
                Some(_) => {
                    self.open.insert(&o.name);
                    continue;
                }
            };
            self.learned.closed.insert(o.name.clone(), why.into());
        }
        // The class of an In or Out operator, the side it stands at and the parameter with its place.
        let mut sides: BTreeMap<&str, (&'static str, &str)> = BTreeMap::new();
        for (k, r) in &self.target.adapters.lowering {
            let side = [("enter ", ENTER), ("leave ", LEAVE)].into_iter().find(|x| k.starts_with(x.0));
            if let (Some((_, side)), Some(order)) = (side, r.operands.get("order")) {
                sides.insert(&r.class, (side, order));
            }
        }
        let mut found: BTreeMap<(&str, &'static str), Vec<(f64, &Object)>> = BTreeMap::new();
        for o in all.iter().filter(|o| self.open.contains(folder_of(&o.name))) {
            let Some((side, order)) = sides.get(o.class.as_str()) else { continue };
            let place = o.params.get(*order).map_or(Some(0.0), |v| v["value"].as_f64()).unwrap_or(-1.0);
            found.entry((folder_of(&o.name), *side)).or_default().push((place, o));
        }
        let read: BTreeSet<(&str, u64)> = s
            .objects
            .iter()
            .flat_map(|o| &o.inputs)
            .filter_map(|w| Some((local(w["src"].as_str()?, &s.root), w["out"].as_u64().unwrap_or(0))))
            .collect();
        for ((home, side), mut list) in found {
            // Equal places count by name.
            list.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
            for (k, (_, o)) in list.iter().enumerate() {
                let wired = match side {
                    ENTER => s.object(home).and_then(|h| h.inputs.get(k)).is_some_and(|w| w["src"].is_string()),
                    _ => read.contains(&(home, k as u64)),
                };
                // One that nothing is connected to is an operator like others.
                if wired {
                    self.borders.insert((home, side, k), &o.name);
                }
            }
        }
    }

    /// The compiler makes this operator with its place and nothing else, so whatever a person set on it is not in the source.
    fn describe_border(&mut self, o: &Object) {
        let order: BTreeSet<&String> =
            self.target.adapters.lowering.values().filter(|r| r.class == o.class).flat_map(|r| r.operands.values()).collect();
        let mut more: Vec<String> =
            o.params.keys().filter(|k| !order.contains(k) && !k.starts_with(FLAG)).map(|k| format!("`{k}`")).collect();
        more.extend(self.flags(o).iter().map(|f| format!("`{f}`")));
        more.extend(o.opaque.as_object().into_iter().flatten().filter(|k| k.0 != "flags").map(|k| format!("`{}`", k.0)));
        if !more.is_empty() {
            let m = format!("{}: the compiler makes this operator without {}; kept in the overlay", o.name, more.join(", "));
            self.note(m);
        }
    }

    fn is_border(&self, name: &str) -> bool {
        self.borders.values().any(|b| *b == name)
    }

    /// Where a wire really comes from, through the borders of the components that are taken apart.
    fn real(&self, name: &'a str, out: u64) -> Option<(&'a str, u64)> {
        let (mut name, mut out) = (name, out);
        for _ in 0..=self.snapshot.objects.len() {
            let next = if self.open.contains(name) {
                let b = self.borders.get(&(name, LEAVE, usize::try_from(out).ok()?))?;
                self.snapshot.object(b)?.inputs.first()?
            } else if let Some(((home, _, k), _)) = self.borders.iter().find(|x| x.0.1 == ENTER && *x.1 == name) {
                self.snapshot.object(home)?.inputs.get(*k)?
            } else {
                return Some((name, out));
            };
            (name, out) = (local(next["src"].as_str()?, &self.snapshot.root), next["out"].as_u64().unwrap_or(0));
        }
        None
    }

    /// References by what they stand for: an operator at a border leads to its source.
    fn reference(&self, ids: Vec<String>) -> Par {
        let known = self.snapshot.ids();
        let name = |id: &String| self.names.get(id).map_or_else(|| id.strip_prefix(EXTERNAL).unwrap_or(id).to_string(), |n| n.to_string());
        let seen: Vec<String> = ids.iter().map(name).collect();
        let real = |id: String| {
            let at = self.names.get(&id).filter(|n| self.is_border(n)).and_then(|n| self.real(n, 0)).filter(|x| x.1 == 0);
            at.map_or(id, |(n, _)| known.get(n).cloned().unwrap_or_else(|| format!("{EXTERNAL}{n}")))
        };
        Par::Ref { ids: ids.into_iter().map(real).collect(), seen }
    }

    /// Identity that the source gives to an operator.
    fn program_id(&self, name: &str) -> String {
        if name == ROOT_NAME {
            return format!("{}/{INSIDE}", self.patch);
        }
        let mut id = self.patch.to_string();
        let mut at = 0;
        for part in name.split('/') {
            at += part.len();
            let _ = write!(id, "/{part}");
            if self.open.contains(&name[..at]) {
                let _ = write!(id, "/{INSIDE}");
            }
            at += 1;
        }
        id
    }

    /// Lets the compiler make the borders of the components for this program and compares them with the network. False if they differ; what
    /// was learned then changes the next attempt.
    fn rehearse(&mut self) -> bool {
        if self.open.is_empty() {
            return true;
        }
        let place = |id: &str| {
            self.place_index(id).map_or_else(
                || format!("{EXTERNAL}{}", self.names.get(id).copied().unwrap_or_else(|| id.strip_prefix(EXTERNAL).unwrap_or(id))),
                |i| self.program_id(&self.ops[i].object.name),
            )
        };
        let mut order = vec![];
        self.walk("", &mut order);
        let nodes = order.iter().map(|i| {
            let o = &self.ops[*i];
            let listed = !o.open || self.learned.listed.contains(&o.object.name);
            let width = o.wires.last().filter(|_| listed).map_or(0, |w| w.0 + 1);
            let mut inputs = vec![None; width];
            for (slot, id, out) in o.wires.iter().filter(|_| listed) {
                inputs[*slot] = Some(Wire { src: place(id), out: *out as u32 });
            }
            let refs = o.params.iter().filter_map(|(k, p)| {
                let Par::Ref { ids, .. } = p else { return None };
                Some((k.clone(), Driver::References { targets: ids.iter().map(|id| place(id)).collect() }))
            });
            Node {
                id: self.program_id(&o.object.name),
                name: o.object.name.clone(),
                class: o.object.class.clone(),
                family: o.class.family.clone(),
                state_id: None,
                position: [0, 0],
                inputs,
                params: refs.collect(),
                content: None,
                after: vec![],
                effects: vec![],
            }
        });
        let mut g = Graph {
            format: String::new(),
            target: String::new(),
            build: String::new(),
            root: self.snapshot.root.clone(),
            module: String::new(),
            patch: self.patch.into(),
            policy: String::new(),
            nodes: nodes.collect(),
            externals: BTreeMap::new(),
            outputs: vec![],
            unresolved: vec![],
            blockers: vec![],
            pulses: vec![],
            generated: BTreeSet::new(),
            edges: BTreeSet::new(),
            ordered: BTreeSet::new(),
            optimized: None,
        };
        let named: Vec<String> = g
            .nodes
            .iter()
            .flat_map(|n| {
                let refs = n.params.values().flat_map(Driver::sources).map(String::from);
                n.inputs.iter().flatten().map(|w| w.src.clone()).chain(refs).collect::<Vec<_>>()
            })
            .filter_map(|id| id.strip_prefix(EXTERNAL).map(String::from))
            .collect();
        for n in named {
            let f = self.externals.get(&n).map_or("OP", String::as_str);
            let class = f.strip_prefix("td/").and_then(|c| self.target.catalog.classes.get(c));
            g.externals.insert(n, class.map_or(f, |c| &c.family).to_string());
        }
        let open: Vec<String> = self.open.iter().map(|n| n.to_string()).collect();
        if let Err(e) = tdc_backend::lower::components(&mut g, &mut Default::default(), self.target) {
            let at = e.logical_path.clone().unwrap_or_default();
            let around = |n: &&String| at.starts_with(self.program_id(n).as_str());
            let one = open.iter().filter(around).max_by_key(|n| n.len()).cloned();
            for n in one.map_or(open, |n| vec![n]) {
                self.learned.closed.insert(n, e.message.clone());
            }
            return false;
        }
        let s = self.snapshot;
        let first = g.clone();
        g.keep_connectors(&|n| {
            let o = s.object(&n.name)?;
            o.params.get(n.params.keys().next()?).map_or(Some(0.0), |v| v["value"].as_f64())
        });
        let (mut kept, mut wrong): (Vec<(String, String)>, BTreeMap<String, String>) = Default::default();
        for (n, before) in g.nodes.iter().zip(&first.nodes) {
            let home = if self.open.contains(n.name.as_str()) { n.name.as_str() } else { folder_of(&n.name) };
            let mut say = |why: String| {
                wrong.entry(home.to_string()).or_insert(why);
            };
            let Some(o) = s.object(&n.name).filter(|o| o.class == n.class) else {
                say(format!("the program would give it the operator {}, which is not there", n.name));
                continue;
            };
            let mut have: Vec<Option<(&str, u64)>> =
                o.inputs.iter().map(|w| Some((local(w["src"].as_str()?, &s.root), w["out"].as_u64().unwrap_or(0)))).collect();
            while have.last().is_some_and(Option::is_none) {
                have.pop();
            }
            let want: Vec<Option<(String, u64)>> =
                n.inputs.iter().map(|w| w.as_ref().map(|w| (g.name_of(&w.src), u64::from(w.out)))).collect();
            if want.iter().map(|w| w.as_ref().map(|w| (w.0.as_str(), w.1))).ne(have.iter().copied()) {
                say(format!("the wires of {} go another way than a program leads them", n.name));
            }
            for (k, d) in &n.params {
                match d {
                    Driver::Constant { value } => {
                        let have = o.params.get(k).map_or(Some(0.0), |v| v["value"].as_f64());
                        if value.as_f64() != have || before.params[k] != *d && self.is_enter(&n.name) {
                            say(format!("the connector of {} has another place than in a program", n.name));
                        }
                    }
                    d => {
                        let i = self.index[n.name.as_str()];
                        let want: Vec<String> = d.sources().iter().map(|t| g.name_of(t)).collect();
                        if !matches!(&self.ops[i].params[k], Par::Ref { seen, .. } if *seen == want) {
                            kept.push((n.name.clone(), k.clone()));
                        }
                    }
                }
            }
        }
        for b in self.borders.values().filter(|b| g.nodes.iter().all(|n| n.name != **b)) {
            wrong.entry(folder_of(b).into()).or_insert(format!("nothing in the source needs {b}"));
        }
        // A reference that comes out differently can make the borders differ, so it goes first.
        if !kept.is_empty() {
            for k in kept {
                self.learned.kept.insert(k, "a program leads this reference through the border of the component");
            }
            return false;
        }
        let ok = wrong.is_empty();
        let list = |n: &String| s.object(n).is_some_and(|o| !o.inputs.is_empty()) && !self.learned.listed.contains(n);
        let more: Vec<String> = wrong.keys().filter(|n| list(n)).cloned().collect();
        if !more.is_empty() {
            self.learned.listed.extend(more);
            return false;
        }
        for (n, why) in wrong {
            // At the top level only a component can be the reason.
            let all: Vec<String> = if n.is_empty() { open.iter().filter(|o| !o.contains('/')).cloned().collect() } else { vec![n] };
            for n in all {
                self.learned.closed.insert(n, why.clone());
            }
        }
        ok
    }

    /// Keeps the settings of an operator that the compiler refuses. False if nothing can be kept.
    fn learn(&mut self, d: &Diagnostic) -> bool {
        // Only a value that the contracts refuse. Any other reason is no fault of a setting.
        let Some(at) = d.logical_path.as_ref().filter(|_| d.code == "E313") else { return false };
        let Some(o) = self.ops.iter().find(|o| self.program_id(&o.object.name) == *at) else { return false };
        let limited = |k: &str| {
            self.target
                .settings(&o.object.class, k)
                .any(|s| s.min.is_some() || s.max.is_some() || s.not_above.is_some() || !s.names_from.is_empty())
        };
        let open: Vec<&String> = o.params.iter().filter(|(k, p)| !matches!(p, Par::Keep) && limited(k)).map(|p| p.0).collect();
        let said = |k: &&&String| d.message.contains(&format!(".{k} ")) || d.message.contains(&format!("`{k}`"));
        let named: Vec<&String> = open.iter().filter(said).copied().collect();
        let all: Vec<(String, String)> =
            if named.is_empty() { open } else { named }.into_iter().map(|k| (o.object.name.clone(), k.clone())).collect();
        let found = !all.is_empty();
        self.learned.kept.extend(all.into_iter().map(|k| (k, "a program must not have this value")));
        found
    }

    fn is_enter(&self, name: &str) -> bool {
        self.borders.iter().any(|(k, b)| k.1 == ENTER && *b == name)
    }

    /// All operators in the order of the source.
    fn walk(&self, home: &str, out: &mut Vec<usize>) {
        for i in self.sorted(home).into_iter().flat_map(|p| p.0) {
            out.push(i);
            if self.ops[i].open {
                self.walk(&self.ops[i].object.name, out);
            }
        }
    }
}

/// `.` never occurs in operator names, so these definitions cannot meet a local binder.
fn wide_name(op: &str, param: &str) -> String {
    format!("{}.{param}", op.replace('/', "."))
}
