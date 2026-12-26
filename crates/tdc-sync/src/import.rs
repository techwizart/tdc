//! Snapshot import to canonical low-level Lisp.
//!
//! One operator becomes one constructor, one component with its network one `component` form. Original abstractions are not recovered. Everything that the
//! language cannot state stays in the overlay, which holds the whole snapshot, and is named in the report.
mod borders;
pub(crate) mod expression;
mod order;
mod print;
mod read;
mod rehearse;
mod settle;

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::lower::Level;
use tdc_backend::snapshot::{Ids, Object, Snapshot};
use tdc_ir::graph::{EXTERNAL, LogicalDriver, folder_of, leaf};
use tdc_schema::schema::{Class, Contract, Target};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::expand::{Budget, SPECIAL};
use tdc_types::types::PyAst;

pub const FORMAT: &str = "tdl.import/1";
const KEEP: &str = "(keep-observed)";
/// Said of a driver that the source holds without understanding it.
const OPAQUE: &str = "written as it is with `opaque`, so nobody knows what it reads";
/// Why a reference stays as it is that a program could only write in another way.
const PASSES: &str = "a program leads this reference through the border of the component";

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
    /// Bound to a parameter of an operator. `raw` is what the network says.
    Bind {
        id: String,
        param: String,
        raw: LogicalDriver,
    },
    /// Follows a control of a component around it, or is bound to it. With a type it is written as an expression.
    Control {
        of: String,
        param: String,
        bind: bool,
        ty: Option<&'static str>,
    },
    /// An expression that the compiler prints like this. `names` are the operators in it by their keys, `keys` with `ids` and `seen` those that
    /// it needs besides controls.
    Expression {
        ty: &'static str,
        body: PyAst,
        names: BTreeMap<String, String>,
        keys: Vec<String>,
        ids: Vec<String>,
        seen: Vec<String>,
        raw: LogicalDriver,
    },
    /// Source text for a driver that nothing interprets.
    Opaque(String),
    Keep,
}

/// A filled input of an operator.
struct Input {
    slot: usize,
    /// Logical id of the operator that it reads, and which output of it.
    id: String,
    out: u64,
}

struct Op<'a> {
    object: &'a Object,
    /// A component that the source writes with its network. Its wires are what its connectors get.
    open: bool,
    class: &'a Class,
    contract: Option<&'a Contract>,
    /// In the order of their slots.
    wires: Vec<Input>,
    trouble: Option<String>,
    params: BTreeMap<String, Par>,
}

impl<'a> Op<'a> {
    /// The contract about inputs. A component of the program gets its connectors from what stands in it.
    fn ports(&self) -> Option<&'a Contract> {
        self.contract.filter(|_| !self.open)
    }

    /// Parameters that name operators, with the logical ids.
    fn refs(&self) -> impl Iterator<Item = (&String, &[String])> {
        self.params.iter().filter_map(|(k, p)| match p {
            Par::Ref { ids, .. } | Par::Expression { ids, .. } => Some((k, &ids[..])),
            Par::Bind { id, .. } => Some((k, std::slice::from_ref(id))),
            _ => None,
        })
    }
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
    /// Operator and parameter of expressions and binds that the compiler does not take in a typed form.
    untyped: BTreeSet<(String, String)>,
}

struct Importer<'a> {
    snapshot: &'a Snapshot,
    target: &'a Target,
    patch: &'a str,
    /// What the policy of the project lets the source say.
    level: Level,
    budget: &'a Budget,
    learned: Learned,
    /// Components that the source takes apart.
    open: BTreeSet<&'a str>,
    /// In and Out operators that the compiler makes, by component, side and connector, and the other way round.
    borders: BTreeMap<(&'a str, &'static str, usize), &'a str>,
    border_at: BTreeMap<&'a str, (&'a str, &'static str, usize)>,
    /// The operators of the snapshot by name, and their logical ids.
    objects: BTreeMap<&'a str, &'a Object>,
    ids: Ids,
    /// Logical id to operator name.
    names: BTreeMap<String, &'a str>,
    ops: Vec<Op<'a>>,
    index: BTreeMap<&'a str, usize>,
    /// How many operators have the same last part of their name. Made together with `index`.
    leaves: BTreeMap<&'a str, usize>,
    /// Types of operators outside the program.
    externals: BTreeMap<String, String>,
    report: Vec<String>,
}

/// Import for a project of the strictest policy and with the usual limits: no code, no expression and no content is written.
pub fn import(s: &Snapshot, module: &str, patch: &str, t: &Target) -> Res<Imported> {
    import_for(s, module, patch, t, Level::Native, &Budget::default())
}

/// Import for a project with this policy and these limits. The source says nothing that the policy refuses. If the compiler refuses the source for
/// another reason, the report says so.
pub fn import_for(s: &Snapshot, module: &str, patch: &str, t: &Target, level: Level, budget: &Budget) -> Res<Imported> {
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
            level,
            budget,
            learned,
            open: BTreeSet::new(),
            borders: BTreeMap::new(),
            border_at: BTreeMap::new(),
            objects: s.objects.iter().map(|o| (o.name.as_str(), o)).collect(),
            ids: s.ids(),
            names: BTreeMap::new(),
            ops: vec![],
            index: BTreeMap::new(),
            leaves: BTreeMap::new(),
            externals: BTreeMap::new(),
            report: vec![],
        };
        // Every new round closes a component, lists its connectors or keeps a parameter, so the rounds come to an end.
        match i.attempt(module) {
            Some(source) => break (i, source),
            None => learned = i.learned,
        }
    };
    let overlay = json!({"format": FORMAT, "module": module, "patch": patch, "snapshot": s});
    Ok(Imported { source, overlay, report: i.report })
}

/// Restores the snapshot that an import started from.
pub fn reexport(overlay: &Value) -> Res<Snapshot> {
    if overlay["format"] != FORMAT {
        return Err(Diagnostic::error("E701", format!("unsupported import overlay format {}", overlay["format"])));
    }
    let s = Snapshot::deserialize(&overlay["snapshot"])
        .map_err(|e| Diagnostic::error("E701", format!("invalid snapshot in the overlay: {e}")))?;
    s.validate()?;
    Ok(s)
}

fn plain_path(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/')
}

impl<'a> Importer<'a> {
    /// The source, or nothing if something was learned that changes it from the start.
    fn attempt(&mut self, module: &str) -> Option<String> {
        self.take_apart();
        self.describe();
        self.collect();
        if !self.drop_unsupported_wires() {
            return None;
        }
        self.type_externals();
        self.settle_references();
        if !self.rehearse() {
            return None;
        }
        let source = self.source(module);
        let Some(d) = self.refusal(&source) else { return Some(source) };
        if self.learn(&d) {
            return None;
        }
        let at = d.logical_path.as_ref().map_or(String::new(), |p| format!(" at {p}"));
        self.note(format!(
            "the compiler refuses this source, which has to be changed before it can be used: {}{at}: {}",
            d.code, d.message
        ));
        Some(source)
    }

    fn note(&mut self, m: String) {
        self.report.push(m);
    }

    /// The network may have the operator from the program that this source replaces. Then its absence is a request to remove it. A document
    /// gives every operator an identity, but no program made them.
    fn leave_out(&mut self, name: &str, why: &str) {
        let managed = !self.snapshot.synthetic_identity && self.object(name).is_some_and(|o| o.logical_id.is_some());
        let so = if managed { "; a program made it, so a plan of this source would remove it from the network" } else { "" };
        self.note(format!("{name}: {why}; the operator stays in the overlay{so}"));
    }

    fn reindex(&mut self) {
        self.index = self.ops.iter().enumerate().map(|(i, o)| (o.object.name.as_str(), i)).collect();
        self.leaves.clear();
        self.ops.iter().for_each(|o| *self.leaves.entry(leaf(&o.object.name)).or_default() += 1);
    }

    fn object(&self, name: &str) -> Option<&'a Object> {
        self.objects.get(name).copied()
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
        if !id.starts_with(EXTERNAL) || name.contains('/') && !self.open.contains(folder_of(name)) {
            return Place::Lost(name);
        }
        let class = self.object(name).map(|o| o.class.as_str()).filter(|c| self.target.catalog.classes.contains_key(*c));
        Place::External(name, class)
    }

    fn place_index(&self, id: &str) -> Option<usize> {
        self.index.get(self.names.get(id)?).copied()
    }

    /// What the network calls the operator behind a logical id.
    fn outer_name<'i>(&'i self, id: &'i str) -> &'i str {
        self.names.get(id).copied().unwrap_or_else(|| id.strip_prefix(EXTERNAL).unwrap_or(id))
    }

    /// Whether `i` is a component around `j`.
    fn holds(&self, i: usize, j: usize) -> bool {
        self.ops[j].object.name.strip_prefix(self.ops[i].object.name.as_str()).is_some_and(|r| r.starts_with('/'))
    }

    /// Whether the source says what the inputs of an operator read. The connectors of a component follow from what its body reads, unless an
    /// attempt has shown that they come out different.
    fn lists_inputs(&self, o: &Op) -> bool {
        !o.open || self.learned.listed.contains(&o.object.name)
    }
}
