//! Native graph: concrete operators, ordered slots, one driver per parameter, and provenance.
use crate::kernel::rank::{Dep, accept_temporal};
use crate::kernel::slice::{NodeRow, SliceError, UNKNOWN, WireRow, validate_slice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::canon;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Span};

pub const FORMAT: &str = "tdl.native/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wire {
    pub src: String,
    #[serde(default)]
    pub out: u32,
}

/// The single writer of one parameter. Modes stay separate: equal values never imply equal drivers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Driver {
    Constant {
        value: Value,
    },
    /// Operator reference held by an operator-valued parameter, by logical id.
    Reference {
        target: String,
    },
    /// Several operators in one parameter, in order. One alone is a `Reference`.
    References {
        targets: Vec<String>,
    },
    Expression {
        expr: String,
        #[serde(default)]
        reads: Vec<String>,
        source: String,
    },
    Bind {
        target: String,
        param: String,
    },
    /// Single-channel export from another operator.
    Export {
        source: String,
        channel: u32,
    },
    KeepObserved,
    ResetToDefault,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    /// Operator name inside the managed root. Inside a component it is a path, such as `leg/knee`.
    pub name: String,
    pub class: String,
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<String>,
    pub position: [i64; 2],
    #[serde(default)]
    pub inputs: Vec<Option<Wire>>,
    #[serde(default)]
    pub params: BTreeMap<String, Driver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub format: String,
    pub target: String,
    pub build: String,
    pub root: String,
    pub module: String,
    pub patch: String,
    pub policy: String,
    pub nodes: Vec<Node>,
    /// Operators outside the managed root that are only read: name to family.
    #[serde(default)]
    pub externals: BTreeMap<String, String>,
    pub outputs: Vec<(String, Vec<Wire>)>,
    /// Facts that no offline source confirms.
    #[serde(default)]
    pub unresolved: Vec<String>,
    /// Reasons why this graph cannot be exported or applied.
    #[serde(default)]
    pub blockers: Vec<Diagnostic>,
    /// One-shot events. Never executed by synchronization.
    #[serde(default)]
    pub pulses: Vec<(String, String)>,
    /// Operators that the compiler built for a value. It owns every parameter that it ever set on them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub generated: BTreeSet<String>,
    /// The In and Out operators that the compiler made for the connectors of components. An operator of the program may have an id that looks alike.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub edges: BTreeSet<String>,
    /// Components whose connectors stand in the order that the program gives, `:inputs`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ordered: BTreeSet<String>,
    /// Absent in the reference build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optimized: Option<Optimized>,
}

/// Field of an operator: id and key.
pub type Place = (String, String);

/// How the operators of an optimized graph relate to those of the reference build. Synchronization needs it to
/// decide what an edit of an operator means.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Optimized {
    /// Level and version of the rules, such as `O1/2`.
    pub ruleset: String,
    /// Operator to the other operators whose values it also computes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shared: BTreeMap<String, Vec<String>>,
    /// Fields of a combined operator that belong to an operator of the reference build.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fused: BTreeMap<String, BTreeMap<String, Place>>,
    /// Operators of the reference build that were not made, with the operator that computes their value now. Empty
    /// if there is none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved: BTreeMap<String, String>,
}

impl Optimized {
    /// Place of a field in the reference build.
    pub fn logical(&self, id: &str, key: &str) -> Place {
        self.fused.get(id).and_then(|f| f.get(key)).cloned().unwrap_or_else(|| (id.into(), key.into()))
    }
}

pub type Fields = BTreeMap<String, Value>;

pub const EXTERNAL: &str = "external:";

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Name used in documents for a node or an external operator.
    pub fn name_of(&self, id: &str) -> String {
        id.strip_prefix(EXTERNAL).map_or_else(|| self.node(id).map_or_else(|| id.to_string(), |n| n.name.clone()), str::to_string)
    }

    pub fn fingerprint(&self) -> String {
        let mut v = serde_json::to_value(self).expect("serializable");
        let m = v.as_object_mut().expect("object");
        m.remove("blockers");
        // Bookkeeping for the merge. It follows from the program and does not describe the network.
        m.remove("generated");
        m.remove("edges");
        m.remove("ordered");
        canon::digest(&v)
    }

    /// Atomic fields of a node: the unit of comparison, merging and writing.
    pub fn fields(&self, n: &Node) -> Fields {
        let mut f = Fields::new();
        f.insert("class".into(), json!(n.class));
        f.insert("name".into(), json!(n.name));
        for (i, w) in n.inputs.iter().enumerate() {
            f.insert(format!("in.{i}"), serde_json::to_value(w).expect("serializable"));
        }
        for (k, d) in &n.params {
            if let Some(v) = d.logical() {
                f.insert(format!("par.{k}"), v);
            }
        }
        if let Some(c) = &n.content {
            f.insert("content".into(), json!(c.text));
        }
        f
    }

    /// Where a field of the reference build is now.
    pub fn physical(&self, p: &Place) -> Option<Place> {
        let fused =
            self.optimized.iter().flat_map(|o| &o.fused).find_map(|(id, f)| Some((id.clone(), f.iter().find(|x| x.1 == p)?.0.clone())));
        fused.or_else(|| self.node(&p.0).filter(|n| self.fields(n).contains_key(&p.1)).map(|_| p.clone()))
    }

    pub fn all_fields(&self) -> BTreeMap<String, Fields> {
        self.nodes.iter().map(|n| (n.id.clone(), self.fields(n))).collect()
    }

    pub fn require_applicable(&self) -> Res<()> {
        self.blockers.first().map_or(Ok(()), |b| Err(Box::new(b.clone())))
    }

    /// Checks the whole graph again. Used after lowering, after a merge and after an import.
    pub fn check(&self, t: &Target) -> Res<()> {
        let mut index = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut rows: Vec<NodeRow> = vec![];
        let fail = |code: &str, n: &Node, m: String| Err(Diagnostic::error(code, m).path(&n.id));
        for n in &self.nodes {
            let Some(c) = t.catalog.classes.get(&n.class) else {
                return fail("E301", n, format!("operator class {} is not in the catalog", n.class));
            };
            if c.family != n.family {
                return fail("E320", n, format!("{} belongs to {}, not {}", n.class, c.family, n.family));
            }
            if is_root(&n.id) != (n.name == ROOT_NAME) || !is_root(&n.id) && !valid_path(&n.name) || !names.insert(&n.name) {
                return fail("E202", n, format!("operator name {:?} is invalid or used twice", n.name));
            }
            // The kernel compares interned identifiers, so duplicates keep their first number.
            let next = index.len() as u32;
            let id = *index.entry(n.id.as_str()).or_insert(next);
            let k = t.adapters.classes.get(&n.class);
            rows.push(NodeRow {
                id,
                family: family(&n.family),
                input_family: k.and_then(|k| k.input_family.as_deref()).map_or(UNKNOWN, family),
                max_inputs: k.and_then(|k| k.max_inputs).unwrap_or(UNKNOWN),
                outputs: k.map_or(UNKNOWN, |k| k.outputs),
            });
            for (p, d) in &n.params {
                let own =
                    p.starts_with(FLAG) || (p == CONTROLS || p == INITIAL) && n.id.ends_with("/@") || p == TOX && t.tox(&n.class).is_some();
                if !own && !c.params.contains_key(p) {
                    return fail("E302", n, format!("{} has no parameter `{p}`", n.class));
                }
                let named: Vec<&str> = if let Driver::Expression { .. } = d { vec![] } else { d.sources() };
                if let Some(x) = named.into_iter().find(|x| !x.starts_with(EXTERNAL) && self.node(x).is_none()) {
                    return fail("E320", n, format!("parameter `{p}` refers to missing operator {x}"));
                }
            }
        }
        let base = self.nodes.len() as u32;
        for (i, (name, fam)) in self.externals.iter().enumerate() {
            index.insert(name, base + i as u32);
            rows.push(NodeRow { id: base + i as u32, family: family(fam), input_family: UNKNOWN, max_inputs: UNKNOWN, outputs: UNKNOWN });
        }
        let borders = self.borders();
        let mut wires = vec![];
        let mut owners = vec![];
        for n in &self.nodes {
            for (slot, w) in n.inputs.iter().enumerate() {
                let Some(w) = w else { continue };
                // A component gives what the operator behind its output gives.
                let inner = borders.get(&(w.src.as_str(), LEAVE, w.out)).map(|i| Wire { src: self.nodes[*i].id.clone(), out: 0 });
                let w = inner.as_ref().unwrap_or(w);
                let src = index.get(w.src.strip_prefix(EXTERNAL).unwrap_or(&w.src)).copied().unwrap_or(u32::MAX);
                let from = self.node(&w.src).filter(|s| t.tox(&s.class).is_some());
                let gives = match from {
                    Some(s) => t.outlet(&s.class, w.out as usize),
                    None => rows.iter().find(|r| r.id == src).and_then(|r| tdc_types::types::FAMILIES.get(r.family as usize)).copied(),
                };
                if let (Some(want), Some(got)) = (t.inlet(&n.class, slot), gives)
                    && want != got
                {
                    return fail("E320", n, format!("input {slot} of {} takes a {want} wire, found {got}", n.class));
                }
                // A component from a file gives at each connector what the file has there, not what its class says.
                if let Some(s) = from.filter(|s| t.tox(&s.class).is_some_and(|x| (w.out as usize) < x.outputs.len())) {
                    let id = u32::MAX - 1 - rows.len() as u32;
                    let gives = t.outlet(&s.class, w.out as usize).map_or(UNKNOWN, family);
                    rows.push(NodeRow { id, family: gives, input_family: UNKNOWN, max_inputs: UNKNOWN, outputs: UNKNOWN });
                    wires.push(WireRow { src: id, src_out: 0, dst: index[n.id.as_str()], slot: slot.min(254) as u8 });
                    owners.push((n, slot, w.clone()));
                    continue;
                }
                wires.push(WireRow { src, src_out: w.out.min(254) as u8, dst: index[n.id.as_str()], slot: slot.min(254) as u8 });
                owners.push((n, slot, w.clone()));
            }
        }
        match validate_slice(&rows, &wires) {
            Ok(()) => {}
            Err(SliceError::DuplicateId(i)) => return fail("E202", &self.nodes[i], format!("duplicate identifier {}", self.nodes[i].id)),
            Err(e) => {
                let (i, why) = match e {
                    SliceError::DanglingSource(i) => (i, "comes from a missing operator"),
                    SliceError::DanglingTarget(i) => (i, "enters a missing operator"),
                    SliceError::FamilyMismatch(i) => (i, "joins incompatible families"),
                    SliceError::SlotOutOfRange(i) => (i, "uses a slot that the operator does not have"),
                    SliceError::OutputOutOfRange(i) => (i, "uses an output that the source does not have"),
                    SliceError::SlotOrder(i) => (i, "repeats or reorders a slot"),
                    SliceError::DuplicateId(i) => (i, "has a duplicated end"),
                };
                let (n, slot, w) = &owners[i];
                return fail("E320", n, format!("wire {} -> {}[{slot}] {why}", w.src, n.id));
            }
        }
        for (k, v) in &self.outputs {
            if let Some(w) = v.iter().find(|w| !index.contains_key(w.src.strip_prefix(EXTERNAL).unwrap_or(&w.src))) {
                return Err(Diagnostic::error("E320", format!("output `{k}` refers to missing operator {}", w.src)));
            }
        }
        self.check_time(t)
    }

    /// Operators that lead wires through the border of a component, by component, side and connector.
    fn borders(&self) -> BTreeMap<(&str, &str, u32), usize> {
        let mut m = BTreeMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            let Some((home, side)) = border(&n.id).filter(|_| self.edges.contains(&n.id)) else { continue };
            // Its only setting is the place among the connectors.
            if let Some(Driver::Constant { value }) = n.params.values().next() {
                m.insert((home, side, value.as_f64().unwrap_or(0.0) as u32), i);
            }
        }
        m
    }

    /// The same network without the operators at the borders of components: every reader reads its real source.
    pub fn direct(&self) -> Graph {
        let borders = self.borders();
        let real = |w: &Wire| {
            let mut w = w.clone();
            for _ in 0..self.nodes.len() {
                let leave = borders.get(&(w.src.as_str(), LEAVE, w.out)).and_then(|i| self.nodes[*i].inputs.first()?.clone());
                let enter = || {
                    let (home, _) = border(&w.src).filter(|b| b.1 == ENTER && self.edges.contains(&w.src))?;
                    let slot = borders.iter().find(|(k, i)| k.0 == home && k.1 == ENTER && self.nodes[**i].id == w.src)?.0.2;
                    self.node(home)?.inputs.get(slot as usize)?.clone()
                };
                match leave.or_else(enter) {
                    Some(next) => w = next,
                    None => break,
                }
            }
            w
        };
        let mut g = self.clone();
        let gone: BTreeSet<&str> = borders.values().map(|i| self.nodes[*i].id.as_str()).collect();
        g.nodes.retain(|n| !gone.contains(n.id.as_str()));
        for n in &mut g.nodes {
            if n.id.ends_with("/@") {
                n.inputs.clear();
            }
            n.inputs.iter_mut().flatten().for_each(|w| *w = real(w));
            for d in n.params.values_mut() {
                let id = |x: &mut String| *x = real(&Wire { src: x.clone(), out: 0 }).src;
                match d {
                    Driver::Reference { target } => id(target),
                    Driver::References { targets } => targets.iter_mut().for_each(id),
                    Driver::Expression { reads, .. } => reads.iter_mut().for_each(id),
                    _ => {}
                }
            }
        }
        g.outputs.iter_mut().flat_map(|o| &mut o.1).for_each(|w| *w = real(w));
        g
    }

    /// Checks that components exist, contain what their ids say, and that no wire crosses their border.
    pub fn check_components(&self) -> Res<()> {
        for n in &self.nodes {
            let fail = |code: &str, m: String| Err(Diagnostic::error(code, m).path(&n.id));
            let home = container(&n.id);
            let folder = home.map_or(Some(""), |c| self.node(c).map(|c| c.name.as_str()));
            let Some(folder) = folder else { return fail("E202", format!("the component of {} does not exist", n.name)) };
            if folder_of(&n.name) != folder {
                return fail(
                    "E202",
                    format!("{} belongs into {folder:?}; a component that was renamed by hand needs its old name back", n.name),
                );
            }
            if let Some(w) = n.inputs.iter().flatten().find(|w| container(&w.src) != home) {
                return fail("E320", format!("the wire {} -> {} crosses the border of a component", w.src, n.id));
            }
        }
        Ok(())
    }

    /// Rejects instantaneous cycles through wires and parameter drivers of concrete operators.
    fn check_time(&self, t: &Target) -> Res<()> {
        let index: BTreeMap<&str, usize> = self.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let borders = self.borders();
        let mut deps = vec![];
        for (to, n) in self.nodes.iter().enumerate() {
            let delayed = |p: &str| t.adapters.classes.get(&n.class).is_some_and(|k| k.delayed_params.iter().any(|d| d == p));
            for (slot, w) in n.inputs.iter().enumerate().filter_map(|(i, w)| Some((i as u32, w.as_ref()?))) {
                let from = borders.get(&(w.src.as_str(), LEAVE, w.out)).or(index.get(w.src.as_str()));
                let to = borders.get(&(n.id.as_str(), ENTER, slot)).copied().unwrap_or(to);
                if let Some(from) = from {
                    deps.push(Dep { from: *from, to, delayed: false });
                }
            }
            for (p, d) in &n.params {
                // A component may read its other parameters; `validate` looks at them one by one.
                let own = is_component(&n.id) && matches!(d, Driver::Expression { .. });
                let settings = |f: &str| index.get(f).is_some_and(|i| reads_only_settings(&self.nodes[*i], d));
                deps.extend(
                    d.sources().iter().filter(|f| !(settings(f) || own && **f == n.id)).filter_map(|f| index.get(f)).map(|from| Dep {
                        from: *from,
                        to,
                        delayed: delayed(p),
                    }),
                );
            }
        }
        if accept_temporal(self.nodes.len(), &deps).is_some() {
            return Ok(());
        }
        let path = crate::validate::find_cycle(self.nodes.len(), &deps).unwrap_or_default();
        let names: Vec<&str> = path.iter().map(|i| self.nodes[*i].id.as_str()).collect();
        Err(Diagnostic::error("E410", format!("operators form an instantaneous cycle: {}", names.join(" -> "))))
    }
}

impl Graph {
    /// Gives connectors that exist already their places back: `known` tells the place of an operator at a border, new ones come after those.
    /// Without it, one more reader in front would push every wire of the component to the next connector. An order that the program wrote stays.
    pub fn keep_connectors(&mut self, known: &dyn Fn(&Node) -> Option<f64>) {
        let mut sides: BTreeMap<(String, &'static str), Vec<(u32, usize)>> = BTreeMap::new();
        for ((home, side, k), i) in self.borders() {
            let side = if side == ENTER { ENTER } else { LEAVE };
            if side == LEAVE || !self.ordered.contains(home) {
                sides.entry((home.into(), side)).or_default().push((k, i));
            }
        }
        for ((home, side), list) in sides {
            let place = |x: &(u32, usize)| known(&self.nodes[x.1]).map_or((1, f64::from(x.0)), |v| (0, v));
            let mut want: Vec<((i32, f64), (u32, usize))> = list.iter().map(|x| (place(x), *x)).collect();
            want.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let to: BTreeMap<u32, u32> = want.iter().enumerate().map(|(n, x)| (x.1.0, n as u32)).collect();
            if to.iter().all(|(a, b)| a == b) {
                continue;
            }
            for (k, i) in &list {
                if let Some(d) = self.nodes[*i].params.values_mut().next() {
                    *d = Driver::Constant { value: json!(f64::from(to[k])) };
                }
            }
            if side == LEAVE {
                for w in self.nodes.iter_mut().flat_map(|n| n.inputs.iter_mut().flatten()).filter(|w| w.src == home) {
                    w.out = to.get(&w.out).copied().unwrap_or(w.out);
                }
            } else if let Some(n) = self.nodes.iter_mut().find(|n| n.id == home) {
                let old = n.inputs.clone();
                for (k, w) in old.into_iter().enumerate() {
                    if let Some(at) = to.get(&(k as u32)) {
                        n.inputs[*at as usize] = w;
                    }
                }
            }
        }
    }
}

fn family(f: &str) -> u8 {
    tdc_types::types::FAMILIES.iter().position(|x| *x == f).map_or(UNKNOWN, |i| i as u8)
}

pub fn valid_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Path segment of an id that stands for the inside of a component. `main/leg/@` is the component `leg` itself and
/// `main/leg/@/knee` an operator in it. Names in a program cannot contain the sign.
pub const INSIDE: &str = "@";

/// Field of a component that lists its controls as JSON text. No parameter of a class can have this name.
pub const CONTROLS: &str = "@controls";

/// Beginning of the field for a switch of an operator, followed by its name in the host. A switch that the program does not name has no field.
pub const FLAG: &str = "@flag.";

/// Field of a component that holds nothing of what the host puts into a new one. Its only value is `EMPTY`.
pub const INITIAL: &str = "@initial";
pub const EMPTY: &str = "empty";

/// Field of a component that comes from a file: which file, and its hash, as JSON text. Such a component is opaque. The program manages its
/// parameters, switches and wires, and nothing ever looks at or changes what is inside. The others are managed, if their id ends with `INSIDE`,
/// or only referenced, if they are externals.
pub const TOX: &str = "@tox";

/// Whether a field is a switch or a state of the operator and not a parameter. The host has no default to go back to.
pub fn is_state(param: &str) -> bool {
    param.starts_with(FLAG) || param == INITIAL || param == TOX
}

/// Name of the managed root itself, which is in the graph only when it has controls. Its id is `main/@`.
pub const ROOT_NAME: &str = ".";

/// Whether an id stands for the managed root.
pub fn is_root(id: &str) -> bool {
    id.split_once('/').is_some_and(|x| x.1 == INSIDE)
}

/// Whether an id stands for a component of the program, the managed root included.
pub fn is_component(id: &str) -> bool {
    id.strip_suffix(INSIDE).is_some_and(|x| x.ends_with('/'))
}

/// Whether an expression reads only parameters of a component that nothing drives, such as its controls. See the same in `validate`.
fn reads_only_settings(n: &Node, d: &Driver) -> bool {
    let Driver::Expression { expr, source, .. } = d else { return false };
    let reads = |k: &str| {
        let name = format!(".par.{k}");
        expr.match_indices(&name).any(|(i, _)| !expr[i + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    };
    let driven = |(k, v): (&String, &Driver)| !matches!(v, Driver::Constant { .. }) && reads(k);
    is_component(&n.id) && source == "td-expr" && !n.params.iter().any(driven)
}

/// Path segments of the operators that lead a wire into and out of a component.
pub const ENTER: &str = "in";
pub const LEAVE: &str = "out";

/// Component and side, for the id of an operator at a border.
pub fn border(id: &str) -> Option<(&str, &'static str)> {
    let home = container(id)?;
    let side = id[home.len() + 1..].split('/').next()?;
    [ENTER, LEAVE].into_iter().find(|s| *s == side).map(|s| (home, s))
}

/// Id of the component that holds an operator, or `None` directly in the root.
pub fn container(id: &str) -> Option<&str> {
    id.rfind("/@/").map(|i| &id[..i + 2])
}

/// Names separated by `/`.
pub fn valid_path(n: &str) -> bool {
    n.split('/').all(valid_name)
}

/// Path of the component in an operator name, empty directly in the root.
pub fn folder_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |x| x.0)
}

/// How operator `from` names operator `to`. Both are names inside the root.
pub fn relative(from: &str, to: &str) -> String {
    if to.starts_with('/') {
        return to.into();
    }
    let up: Vec<&str> = folder_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let down: Vec<&str> = to.split('/').collect();
    let same = up.iter().zip(&down[..down.len() - 1]).take_while(|(a, b)| a == b).count();
    format!("{}{}", "../".repeat(up.len() - same), down[same..].join("/"))
}

/// How code in operator `from` calls operator `to`. A component around it is its parent; `op` would look for a neighbor.
pub fn call(from: &str, to: &str) -> String {
    let depth = |n: &str| n.matches('/').count();
    let up = match to {
        ROOT_NAME => depth(from) + 1,
        _ if from.starts_with(&format!("{to}/")) => depth(from) - depth(to),
        _ => return format!("op('{}')", relative(from, to)),
    };
    if up == 1 { "parent()".into() } else { format!("parent({up})") }
}

/// Inverse of `call`: the name of the operator, if the text is such a call.
pub fn called(from: &str, text: &str) -> Option<String> {
    if let Some(n) = text.strip_prefix("op('").and_then(|t| t.strip_suffix("')")) {
        return Some(resolve(from, n));
    }
    let n = text.strip_prefix("parent(")?.strip_suffix(')')?;
    let up: usize = if n.is_empty() { 1 } else { n.parse().ok()? };
    let parts: Vec<&str> = from.split('/').collect();
    match parts.len().checked_sub(up)? {
        _ if up == 0 => None,
        0 => Some(ROOT_NAME.into()),
        k => Some(parts[..k].join("/")),
    }
}

/// Inverse of `relative`. Text that leaves the root stays as it is.
pub fn resolve(from: &str, text: &str) -> String {
    if text.starts_with('/') {
        return text.into();
    }
    let mut at: Vec<&str> = folder_of(from).split('/').filter(|s| !s.is_empty()).collect();
    for s in text.split('/') {
        if s != ".." {
            at.push(s);
        } else if at.pop().is_none() {
            return text.into();
        }
    }
    at.join("/")
}

impl Driver {
    /// Comparable value of the driver, or `None` when it expresses no desired value.
    pub fn logical(&self) -> Option<Value> {
        Some(match self {
            Driver::Expression { expr, .. } => json!({"mode": "expression", "expr": expr}),
            Driver::KeepObserved | Driver::ResetToDefault => return None,
            d => serde_json::to_value(d).expect("serializable"),
        })
    }

    /// Inverse of `logical`. Values that no driver represents stay with the host.
    pub fn from_logical(v: &Value) -> Driver {
        let expr = v["expr"].as_str().filter(|_| v["mode"] == "expression");
        match expr {
            Some(e) => Driver::Expression { expr: e.to_string(), reads: vec![], source: "observed".into() },
            None => serde_json::from_value(v.clone()).unwrap_or(Driver::KeepObserved),
        }
    }

    /// Operators whose value or identity the driver uses.
    pub fn sources(&self) -> Vec<&str> {
        match self {
            Driver::Reference { target } | Driver::Bind { target, .. } => vec![target],
            Driver::References { targets } => targets.iter().map(String::as_str).collect(),
            Driver::Export { source, .. } => vec![source],
            Driver::Expression { reads, .. } => reads.iter().map(String::as_str).collect(),
            Driver::Constant { .. } | Driver::KeepObserved | Driver::ResetToDefault => vec![],
        }
    }

    /// Follows the first channel of another operator, and nothing else. Such a driver may read an equal operator.
    pub fn follows(&self) -> Option<&str> {
        match self {
            Driver::Export { source, channel: 0 } => Some(source),
            Driver::Expression { reads, source, .. } if source == "channel" => reads.first().map(String::as_str),
            _ => None,
        }
    }

    pub fn is_code(&self) -> bool {
        matches!(self, Driver::Expression { .. } | Driver::Bind { .. })
    }
}

/// Provenance of one physical field (or of a node when `field` is `None`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub physical: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Logical values that this field came from.
    pub logical: Vec<String>,
    pub spans: Vec<Span>,
    pub calls: Vec<Span>,
    pub macros: Vec<Span>,
    pub passes: Vec<String>,
    /// `unique_literal` when exactly one source literal can absorb an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OriginMap {
    /// SHA-256 of every source file the spans refer to.
    pub files: BTreeMap<String, String>,
    pub entries: Vec<Origin>,
    /// Logical values without a physical counterpart, with the reason.
    pub eliminated: Vec<(String, String)>,
}

impl OriginMap {
    /// Records of one operator. A field is `name`, `in.0`, `par.gain`, or a bare parameter name.
    pub fn find(&self, id: &str, field: Option<&str>) -> Vec<&Origin> {
        let with = |want: Option<&str>| -> Vec<&Origin> {
            self.entries
                .iter()
                .filter(|o| (o.physical == id || o.logical.iter().any(|l| l == id)) && (want.is_none() || o.field.as_deref() == want))
                .collect()
        };
        match (with(field), field) {
            (v, Some(f)) if v.is_empty() => with(Some(&format!("par.{f}"))),
            (v, _) => v,
        }
    }
}
