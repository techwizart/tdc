//! Three-way synchronization: author intent, confirmed base and live observation.
//! Every scalar decision is taken by the verified kernel function `resolve_field`.
use crate::plan::observed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_ir::graph::{Content, Driver, EXTERNAL, Fields, Graph, Node, Place, Wire, container, folder_of, relative, resolve};
use tdc_ir::kernel::merge::{FieldFacts, Resolution, resolve_field};
use tdc_ir::kernel::share::ambiguous_edit;
use tdc_optimizer::{OptLevel, Options};
use tdc_schema::canon::Interner;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Override {
    pub value: Value,
    #[serde(default)]
    pub pin: bool,
}

/// Manual deltas relative to the author graph. Stored in Git, keyed by logical id and field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overrides {
    #[serde(default)]
    pub fields: BTreeMap<String, BTreeMap<String, Override>>,
    /// Author nodes that were deliberately deleted by hand.
    #[serde(default)]
    pub tombstones: BTreeSet<String>,
}

impl Overrides {
    pub fn get(&self, id: &str, key: &str) -> Option<&Override> {
        self.fields.get(id)?.get(key)
    }

    pub fn set(&mut self, id: &str, key: &str, value: Value, pin: bool) {
        self.fields.entry(id.into()).or_default().insert(key.into(), Override { value, pin });
    }

    /// Gives a field back to the author. Returns whether an entry existed.
    pub fn release(&mut self, id: &str, key: &str) -> bool {
        let Some(f) = self.fields.get_mut(id) else { return false };
        let hit = f.remove(key).is_some();
        if f.is_empty() {
            self.fields.remove(id);
        }
        hit
    }

    pub fn count(&self) -> usize {
        self.fields.values().map(BTreeMap::len).sum()
    }

    pub fn pins(&self) -> usize {
        self.fields.values().flat_map(BTreeMap::values).filter(|o| o.pin).count()
    }

    /// Applies the deltas to an author graph. Deltas for fields that the author no longer controls are ignored.
    pub fn apply(&self, author: &Graph) -> Graph {
        let mut g = author.clone();
        g.nodes.retain(|n| !self.tombstones.contains(&n.id));
        let old: BTreeMap<String, String> = author.nodes.iter().map(|n| (n.id.clone(), n.name.clone())).collect();
        for n in &mut g.nodes {
            for (k, o) in self.fields.get(&n.id).into_iter().flatten() {
                set_field(n, k, &o.value);
            }
        }
        // A component that got another name takes everything in it along.
        let mut new: BTreeMap<String, String> = BTreeMap::new();
        let mut order: Vec<usize> = (0..g.nodes.len()).collect();
        order.sort_by_key(|i| g.nodes[*i].id.matches("/@").count());
        for i in order {
            let n = &mut g.nodes[i];
            if let Some(home) = container(&n.id).and_then(|c| new.get(c)) {
                n.name = format!("{home}/{}", leaf(&n.name));
            }
            new.insert(n.id.clone(), n.name.clone());
        }
        // Generated expressions print operator names, so a renamed source is printed again.
        if old.iter().any(|(id, a)| new.get(id).is_some_and(|b| a != b)) {
            for n in &mut g.nodes {
                let (from, to) = (old[&n.id].as_str(), n.name.as_str());
                for d in n.params.values_mut() {
                    if let Driver::Expression { expr, reads, .. } = d {
                        let at = |x: &str| reads.iter().find(|r| old.get(*r).is_some_and(|a| a == x)).and_then(|r| new.get(r)).cloned();
                        *expr = readdress(expr, from, to, &at);
                    }
                }
            }
        }
        g
    }
}

fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Prints the operators that code names by `op('NAME')` again, for an operator that was called `from` and is called `to` now. `new` gives the
/// present name of an operator by its earlier one.
fn readdress(code: &str, from: &str, to: &str, new: &dyn Fn(&str) -> Option<String>) -> String {
    const CALL: &str = "op('";
    let (mut out, mut rest) = (String::new(), code);
    while let Some((before, after)) = rest.split_once(CALL) {
        let (name, tail) = after.split_at(after.find('\'').unwrap_or(after.len()));
        out.push_str(before);
        out.push_str(CALL);
        match new(&resolve(from, name)) {
            Some(n) => out.push_str(&relative(to, &n)),
            None => out.push_str(name),
        }
        rest = tail;
    }
    out + rest
}

/// The program with the connectors of its components where they are already: as in the program that was sent last, else as in the network.
/// Every plan starts from it, so that a new reader changes no wire that others use.
pub fn steady(author: &Graph, before: Option<&Graph>, live: &Snapshot) -> Graph {
    let mut g = author.clone();
    g.keep_connectors(&|n| {
        let key = n.params.keys().next()?;
        if let Some(b) = before.and_then(|b| b.node(&n.id)) {
            return match b.params.get(key)? {
                Driver::Constant { value } => value.as_f64(),
                _ => None,
            };
        }
        let o = live.by_id(&n.id)?;
        // A setting that a host does not list holds its default, the first place.
        o.params.get(key).map_or(Some(0.0), |v| v["value"].as_f64())
    });
    g
}

/// Whole input list as one value, used when slot counts differ.
const INPUTS: &str = "inputs";

fn set_field(n: &mut Node, key: &str, v: &Value) {
    let wire = |v: &Value| serde_json::from_value::<Option<Wire>>(v.clone()).unwrap_or(None);
    if let Some(p) = key.strip_prefix("par.") {
        n.params.insert(p.into(), Driver::from_logical(v));
    } else if key == INPUTS {
        n.inputs = v.as_array().into_iter().flatten().map(wire).collect();
    } else if let Some(i) = key.strip_prefix("in.").and_then(|s| s.parse::<usize>().ok()) {
        while n.inputs.len() <= i {
            n.inputs.push(None);
        }
        n.inputs[i] = wire(v);
    } else if key == "name" {
        n.name = v.as_str().unwrap_or(&n.name).to_string();
    } else if key == "content" {
        let text = v.as_str().unwrap_or_default().to_string();
        let asset = n.content.take().and_then(|c| c.asset);
        n.content = Some(Content { sha256: tdc_schema::canon::sha256_hex(text.as_bytes()), text, asset });
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    pub class: String,
    pub handle: Option<String>,
    /// Switches at the read-back, also those that the program does not manage. A program that names one later can tell then whether a
    /// person moved it in between.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flags: BTreeMap<String, bool>,
}

/// Last state that was confirmed by a read-back. Replaced as a whole and never edited.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Base {
    pub format: String,
    pub root: String,
    pub project: String,
    pub session: String,
    pub revision: String,
    pub author: Graph,
    pub overrides: Overrides,
    /// Every field seen at read-back, including fields that the project does not control.
    pub confirmed: BTreeMap<String, Fields>,
    pub objects: BTreeMap<String, Known>,
    /// Settings that the host itself gave to operators when this project created them, by class. Everything else that
    /// the program does not control was set by a person.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub factory: BTreeMap<String, Fields>,
}

impl Base {
    /// Earlier versions kept a list or a pattern as one reference to an operator with that strange name. Read again today, the same text has
    /// another form, which must not look like an edit.
    fn modern(&self, t: &Target) -> Option<Base> {
        let ids: BTreeMap<&str, &str> = self.objects.iter().map(|(id, k)| (k.name.as_str(), id.as_str())).collect();
        let new = |id: &str, key: &str, v: &Value| -> Option<Value> {
            let text = v["target"].as_str().filter(|_| v["mode"] == "reference")?.strip_prefix(EXTERNAL)?;
            let class = &self.objects.get(id)?.class;
            if !t.several(class, key.strip_prefix("par.")?) {
                return None;
            }
            if tdc_schema::resolve::is_pattern(text) {
                return Some(json!({"mode": "constant", "value": text}));
            }
            let one = |w: &str| {
                let w = w.strip_prefix(&self.root).and_then(|r| r.strip_prefix('/')).unwrap_or(w);
                ids.get(w).map_or_else(|| format!("{EXTERNAL}{w}"), |i| i.to_string())
            };
            let all: Vec<String> = text.split_whitespace().map(one).collect();
            (all.len() > 1).then(|| json!({"mode": "references", "targets": all}))
        };
        let mut b: Option<Base> = None;
        for (id, f) in &self.confirmed {
            for (k, v) in f {
                if let Some(v) = new(id, k, v) {
                    b.get_or_insert_with(|| self.clone()).confirmed.get_mut(id)?.insert(k.clone(), v);
                }
            }
        }
        for (id, f) in &self.overrides.fields {
            for (k, o) in f {
                if let Some(v) = new(id, k, &o.value) {
                    b.get_or_insert_with(|| self.clone()).overrides.set(id, k, v, o.pin);
                }
            }
        }
        b
    }

    pub fn confirm(author: &Graph, overrides: &Overrides, live: &Snapshot, t: &Target) -> Base {
        let ids = live.ids();
        // An operator that carries our tag but is not part of the program stays unknown, so a later program
        // cannot take it over silently.
        let program = overrides.apply(author);
        let managed: Vec<&Object> = live.objects.iter().filter(|o| program.node(&ids[&o.name]).is_some()).collect();
        Base {
            format: "tdl.base/1".into(),
            root: live.root.clone(),
            project: live.project.clone(),
            session: live.session.clone(),
            revision: live.revision(),
            author: author.clone(),
            overrides: overrides.clone(),
            confirmed: managed
                .iter()
                .map(|o| {
                    let mut f = live.fields(o, &ids, t);
                    f.insert("defaults_observed".into(), json!(o.defaults_observed));
                    (ids[&o.name].clone(), f)
                })
                .collect(),
            objects: managed
                .iter()
                .map(|o| {
                    (
                        ids[&o.name].clone(),
                        Known { name: o.name.clone(), class: o.class.clone(), handle: o.handle.clone(), flags: o.flags.clone() },
                    )
                })
                .collect(),
            factory: BTreeMap::new(),
        }
    }

    /// Keeps what is known about the host, and learns from the operators that `created` names. The read-back follows
    /// their creation at once, so nobody else has set anything on them.
    pub fn learn(mut self, previous: Option<&Base>, created: &BTreeSet<String>) -> Base {
        self.factory = previous.map(|b| b.factory.clone()).unwrap_or_default();
        let program = self.overrides.apply(&self.author);
        for n in program.nodes.iter().filter(|n| created.contains(&n.id)) {
            let want = program.fields(n);
            let class = self.factory.entry(n.class.clone()).or_default();
            for (k, v) in self.confirmed.get(&n.id).into_iter().flatten().filter(|(k, _)| k.starts_with("par.") && !want.contains_key(*k)) {
                class.insert(k.clone(), v.clone());
            }
        }
        self
    }

    /// The base for the plan that follows an interrupted request. `made` are the handles of the operators that the host created for it, `author` and
    /// `result` its program and what it promised. Such an operator counts as ours as far as it got: what still rests is set by the next plan, and
    /// a value that is neither at rest nor promised is somebody's edit. `None` if nothing of the request is there. Never saved as it is.
    pub fn resume(
        base: Option<&Base>,
        (author, overrides): (&Graph, &Overrides),
        result: &BTreeMap<String, Fields>,
        made: &BTreeMap<String, String>,
        live: &Snapshot,
        t: &Target,
    ) -> Option<Base> {
        let ids = live.ids();
        let none = || Graph {
            nodes: vec![],
            outputs: vec![],
            generated: BTreeSet::new(),
            edges: BTreeSet::new(),
            ordered: BTreeSet::new(),
            ..author.clone()
        };
        let mut b = base
            .cloned()
            .unwrap_or_else(|| Base { overrides: overrides.clone(), ..Base::confirm(&none(), &Overrides::default(), live, t) });
        let mut found = false;
        let same = |a: &Value, b: &Value| tdc_schema::canon::canonical(a) == tdc_schema::canon::canonical(b);
        for n in &author.nodes {
            let Some(o) = live.by_id(&n.id).filter(|o| o.handle.is_some() && o.handle.as_ref() == made.get(&n.id)) else { continue };
            let Some(want) = result.get(&n.id).filter(|_| !b.objects.contains_key(&n.id)) else { continue };
            let have = live.fields(o, &ids, t);
            let (mut node, mut seen) = (n.clone(), have.clone());
            for (k, w) in want.iter().filter(|x| x.0 != "class" && x.0 != "name") {
                let now = observed(o, &have, k);
                let rest = match k.split_once('.') {
                    // Nobody knows how the switches of a new operator stood, so the program decides.
                    Some(("par", p)) if p.starts_with(tdc_ir::graph::FLAG) => now.clone().unwrap_or_default(),
                    Some(("par", _)) => crate::plan::default_value(),
                    Some(_) => Value::Null,
                    None => json!(""),
                };
                let at_rest = now.as_ref().is_none_or(|v| same(v, &rest)) && !now.as_ref().is_some_and(|v| same(v, w));
                if at_rest {
                    if let Some(p) = k.strip_prefix("par.") {
                        node.params.remove(p);
                    } else {
                        set_field(&mut node, k, &rest);
                    }
                } else if !now.is_some_and(|v| same(&v, w)) {
                    seen.insert(k.clone(), w.clone());
                }
            }
            let name = want.get("name").and_then(Value::as_str).unwrap_or(&o.name).to_string();
            seen.insert("name".into(), json!(name));
            seen.insert("defaults_observed".into(), json!(o.defaults_observed));
            b.confirmed.insert(n.id.clone(), seen);
            b.objects.insert(n.id.clone(), Known { name, class: o.class.clone(), handle: o.handle.clone(), flags: o.flags.clone() });
            let sets = [
                (&author.generated, &mut b.author.generated),
                (&author.edges, &mut b.author.edges),
                (&author.ordered, &mut b.author.ordered),
            ];
            for (from, to) in sets {
                if from.contains(&n.id) {
                    to.insert(n.id.clone());
                }
            }
            b.author.nodes.push(node);
            found = true;
        }
        found.then_some(b)
    }

    /// Whether a person changed a setting of an operator that the program does not control.
    fn by_hand(&self, n: &Node, want: &Fields) -> bool {
        let Some(have) = self.confirmed.get(&n.id) else { return false };
        let default = crate::plan::default_value();
        let factory = self.factory.get(&n.class);
        let keys = have.keys().chain(factory.into_iter().flat_map(Fields::keys));
        let same = |k: &String| have.get(k).unwrap_or(&default) == factory.and_then(|f| f.get(k)).unwrap_or(&default);
        keys.filter(|k| k.starts_with("par.") && !want.contains_key(*k)).any(|k| !same(k))
    }
}

/// What the optimizer has to know about manual work and about the confirmed network. `own` are overrides from a file
/// that no network confirmed yet.
pub fn optimizer_options(level: OptLevel, own: Option<&Overrides>, base: Option<&Base>, decisions: &Decisions) -> Options {
    let mut o = Options { level, ..Default::default() };
    if level == OptLevel::O0 {
        return o;
    }
    let was = base.and_then(|b| b.author.optimized.as_ref());
    // Operators with a manual value. A new name alone says nothing about the value.
    let mut valued = BTreeSet::new();
    for x in own.into_iter().chain(base.map(|b| &b.overrides)) {
        valued.extend(x.tombstones.iter().cloned());
        for (id, fields) in &x.fields {
            // The value belongs to an operator that was combined with this one.
            valued.extend(was.iter().flat_map(|w| fields.keys().filter(|k| *k != "name").map(|k| w.logical(id, k).0)));
            if fields.keys().any(|k| k == INPUTS || k.starts_with("in.")) {
                o.fixed.insert(id.clone());
            }
            if fields.keys().all(|k| k == "name") {
                o.named.insert(id.clone());
            } else {
                valued.insert(id.clone());
            }
        }
    }
    // A person gave a manual value to this one operator, so it needs an operator of its own.
    for (address, _) in decisions.iter().filter(|d| *d.1 != Choice::Source) {
        valued.insert(address.split_once('#').map_or(address.as_str(), |x| x.0).to_string());
    }
    o.named.retain(|id| !valued.contains(id));
    o.protected = valued;
    o.protected.extend(o.named.iter().cloned());
    let Some(b) = base else { return o };
    o.existing = b.author.nodes.iter().map(|n| n.id.clone()).collect();
    o.merged = was.map(|w| w.moved.clone()).unwrap_or_default();
    let program = b.overrides.apply(&b.author);
    for n in &program.nodes {
        if b.by_hand(n, &program.fields(n)) {
            o.fixed.insert(n.id.clone());
        }
    }
    o
}

impl Base {
    /// Moves the base to a new host session. Handles never survive a session, so the caller must have
    /// asked a person. Logical ids, owner tags and classes must all still agree. Confirmed values stay,
    /// so edits made in between remain visible.
    pub fn rebind(&self, live: &Snapshot) -> Res<Base> {
        self.rebind_accepting(live, &BTreeSet::new())
    }

    /// Like `rebind`. Within one session a new handle means that the operator was replaced, so each
    /// replacement has to be named.
    pub fn rebind_accepting(&self, live: &Snapshot, replaced: &BTreeSet<String>) -> Res<Base> {
        live.validate()?;
        if live.synthetic_identity || !live.complete || live.root != self.root || live.project != self.project {
            return Err(Diagnostic::error("E712", "only a complete snapshot of the same project and root can carry a base over"));
        }
        let mut b = self.clone();
        if let Some(id) = replaced.iter().find(|id| !self.objects.contains_key(*id)) {
            return Err(Diagnostic::error("E201", format!("{id} is not a managed operator")).path(id));
        }
        for (id, k) in &mut b.objects {
            match live.by_id(id) {
                Some(o) if live.session == self.session && o.handle != k.handle && !replaced.contains(id) => {
                    return Err(Diagnostic::error("E712", format!("{id} was replaced by another object in the same session"))
                        .path(id)
                        .fix(format!("inspect the operator, then accept it with --replaced {id}"), None));
                }
                Some(o) if o.class == k.class && o.handle.is_some() => k.handle = o.handle.clone(),
                Some(_) => return Err(Diagnostic::error("E712", format!("{id} changed its class or has no handle")).path(id)),
                // Present but no longer ours is not the same as deleted.
                None if live.objects.iter().any(|o| o.name == k.name || o.handle.is_some() && o.handle == k.handle) => {
                    return Err(Diagnostic::error("E712", format!("ownership of {id} is not confirmed any more")).path(id));
                }
                // The snapshot is complete, so the operator was deleted. The merge decides what that means.
                None => k.handle = None,
            }
        }
        b.session = live.session.clone();
        Ok(b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Take the program value and drop the manual one.
    Source,
    /// Keep the observed value as an override.
    Live,
    /// Keep the observed value and protect it from later program changes.
    Pin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    pub code: String,
    /// divergent, source_masked, pin_edited, protected, delete_edit, shared, identity or invalid_result.
    pub reason: String,
    pub id: String,
    pub field: Option<String>,
    pub base: Value,
    pub source: Value,
    pub live: Value,
    pub choices: Vec<Choice>,
    /// Other values that the same operator computes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<String>,
}

impl Conflict {
    /// Address accepted by `tdl sync resolve`.
    pub fn address(&self) -> String {
        address(&self.id, self.field.as_deref())
    }

    pub fn diagnostic(&self) -> Box<Diagnostic> {
        if !self.shares.is_empty() {
            let m = format!("{} was changed by hand, but this operator also computes {}", self.address(), self.shares.join(", "));
            return Diagnostic::error(&self.code, m)
                .path(&self.id)
                .fix("choose `live` to give the edit to this value alone, or `source` to discard it", None);
        }
        Diagnostic::error(
            &self.code,
            format!("{} conflict at {}: base {}, source {}, live {}", self.reason, self.address(), self.base, self.source, self.live),
        )
        .path(&self.id)
    }
}

fn address(id: &str, field: Option<&str>) -> String {
    field.map_or_else(|| id.to_string(), |f| format!("{id}#{f}"))
}

pub type Decisions = BTreeMap<String, Choice>;

#[derive(Clone, Debug)]
pub struct Merged {
    pub graph: Graph,
    /// The program as it was compared, with connectors that keep their places. It is what a new base has to hold.
    pub author: Graph,
    pub overrides: Overrides,
    pub conflicts: Vec<Conflict>,
    pub deletes: BTreeSet<String>,
    pub notes: Vec<String>,
}

impl Merged {
    pub fn require_clean(&self) -> Res<()> {
        self.conflicts.first().map_or(Ok(()), |c| Err(c.diagnostic()))
    }
}

struct Merge<'a> {
    base: &'a Base,
    decisions: &'a Decisions,
    pool: Interner,
    conflicts: Vec<Conflict>,
    overrides: Overrides,
    notes: Vec<String>,
    /// Confirmed overrides, at the places that the fields have in the new graph.
    previous: Overrides,
    /// Fields of the new graph that another operator held when the network was confirmed.
    arrived: BTreeMap<Place, Arrived>,
    /// Fields that left their operator. The old operator takes the value of the program.
    vacated: BTreeSet<Place>,
}

/// Old author value, confirmed value and observation of a field that moved.
type Arrived = [Option<Value>; 3];

/// Which names the components had and have, to tell what follows from a new name of a component.
struct Names<'a> {
    base: BTreeMap<&'a str, &'a str>,
    live: BTreeMap<&'a str, &'a str>,
    moved: bool,
}

impl<'a> Names<'a> {
    fn new(base: &'a Base, live: &'a Snapshot) -> Names<'a> {
        let was: BTreeMap<&str, &str> = base.objects.iter().map(|(id, k)| (id.as_str(), k.name.as_str())).collect();
        let is: BTreeMap<&str, &str> = was.keys().filter_map(|id| live.by_id(id).map(|o| (*id, o.name.as_str()))).collect();
        let moved = is.iter().any(|(id, n)| was[id] != *n);
        Names { base: was, live: is, moved }
    }

    /// The name of an operator as if its component still had the name `home`.
    fn within(names: &BTreeMap<&str, &str>, id: &str, name: &Value, home: Option<&str>) -> Option<Value> {
        let (name, now) = (name.as_str()?, names.get(container(id)?)?);
        let home = home.filter(|_| folder_of(name) == *now)?;
        Some(json!(format!("{home}/{}", leaf(name))))
    }

    /// Code of the program with the names that the network had when it was confirmed. `was` are the names in that program.
    fn confirmed(&self, id: &str, v: &Value, was: &BTreeMap<&str, &str>) -> Value {
        let (Some(code), Some(from), Some(to)) = (v["expr"].as_str().filter(|_| v["mode"] == "expression"), was.get(id), self.base.get(id))
        else {
            return v.clone();
        };
        let at = |x: &str| was.iter().find(|n| *n.1 == x).and_then(|n| self.base.get(n.0)).map(|n| n.to_string());
        json!({"mode": "expression", "expr": readdress(code, from, to, &at)})
    }

    /// Whether `live` is what `base` says after others got new names.
    fn follows(&self, id: &str, base: &Value, live: &Value) -> bool {
        let code = |v: &Value| v["expr"].as_str().filter(|_| v["mode"] == "expression").map(String::from);
        let (Some(b), Some(l), Some(from), Some(to)) = (code(base), code(live), self.base.get(id), self.live.get(id)) else {
            return false;
        };
        let at = |x: &str| self.base.iter().find(|n| *n.1 == x).and_then(|n| self.live.get(n.0)).map(|n| n.to_string());
        self.moved && b != l && readdress(&b, from, to, &at) == l
    }
}

impl Merge<'_> {
    fn conflict(&mut self, code: &str, reason: &str, id: &str, field: Option<&str>, v: [&Value; 3], choices: &[Choice]) {
        let [base, source, live] = v.map(Clone::clone);
        self.conflicts.push(Conflict {
            code: code.into(),
            reason: reason.into(),
            id: id.into(),
            field: field.map(Into::into),
            base,
            source,
            live,
            choices: choices.to_vec(),
            shares: vec![],
        });
    }

    /// Follows fields whose operator was combined with another one, or is not any more.
    fn relocate(&mut self, author: &Graph, live: &Snapshot, ids: &BTreeMap<String, String>, t: &Target) {
        let Some(was) = &self.base.author.optimized else { return };
        let old = self.base.author.all_fields();
        for (id, fields) in &was.fused {
            let have = live.by_id(id).map(|o| (o, live.fields(o, ids, t)));
            for (key, place) in fields {
                let from = (id.clone(), key.clone());
                let now = author.physical(place);
                if now.as_ref() == Some(&from) {
                    continue;
                }
                // Without a new place the field is judged where it is.
                let Some(to) = now else { continue };
                self.vacated.insert(from);
                let before = old.get(id).and_then(|f| f.get(key)).cloned();
                let base = self.base.confirmed.get(id).and_then(|f| f.get(key)).cloned();
                let seen = have.as_ref().and_then(|(o, f)| observed(o, f, key));
                if let Some(o) = self.base.overrides.get(id, key).cloned() {
                    self.previous.release(id, key);
                    self.previous.set(&to.0, &to.1, o.value, o.pin);
                    self.notes.push(format!("the manual value of {id}#{key} moves to {}#{}", to.0, to.1));
                }
                self.arrived.insert(to, [before, base, seen]);
            }
        }
    }

    /// An edit of an operator that computes several values has no single meaning. Returns the fields that
    /// were edited, with the value to restore where the person chose the program.
    fn shared(&mut self, id: &str, with: &[String], rows: &[(String, [Option<Value>; 3])]) -> Vec<(String, Option<Value>)> {
        let mut back = vec![];
        for (key, [base, author, live]) in rows {
            let [b, l] = [base, live].map(|v| self.pool.optional(v.as_ref()));
            let a = author.as_ref().map_or(b, |v| self.pool.value(v));
            if !ambiguous_edit(b, a, l) {
                continue;
            }
            if self.decisions.get(&address(id, Some(key))) == Some(&Choice::Source) {
                let v = author.clone().or_else(|| base.clone()).unwrap_or_else(crate::plan::default_value);
                back.push((key.clone(), Some(v)));
                continue;
            }
            let v = [base, author, live].map(|v| v.clone().unwrap_or_default());
            self.conflict("E521", "shared", id, Some(key), [&v[0], &v[1], &v[2]], &[Choice::Source, Choice::Live]);
            self.conflicts.last_mut().expect("just pushed").shares = with.to_vec();
            back.push((key.clone(), None));
        }
        back
    }

    /// Resolves one atomic field and records the remaining manual delta.
    #[allow(clippy::too_many_arguments)]
    fn field(&mut self, id: &str, key: &str, old: Option<&Value>, base: Option<&Value>, author: &Value, live: Option<&Value>) {
        let previous = self.previous.get(id, key).cloned();
        let previous = previous.as_ref();
        let moved = self.arrived.get(&(id.to_string(), key.to_string())).cloned();
        let (old, base, live) = match &moved {
            Some([o, b, l]) => (o.as_ref(), b.as_ref(), l.as_ref()),
            None => (old, base, live),
        };
        let pinned = previous.is_some_and(|o| o.pin);
        // An unobserved field gives no evidence of an edit, so it counts as unchanged.
        let null = Value::Null;
        let live = live.or(base);
        let f = FieldFacts {
            // A field that the author did not control before has the confirmed observation as its origin.
            author_base: self.pool.optional(old.or(base)),
            base: self.pool.optional(base),
            author: self.pool.value(author),
            live: self.pool.optional(live),
            has_override: previous.is_some(),
            pinned,
            writable: key != "class" && ![base, live].iter().flatten().any(|v| v["mode"] == "opaque"),
        };
        let l = live.unwrap_or(&null).clone();
        let mut keep = |value: Value, pin: bool| {
            if pin || self.pool.value(&value) != f.author {
                self.overrides.set(id, key, value, pin);
            }
        };
        let (reason, choices): (&str, &[Choice]) = match resolve_field(&f) {
            Resolution::Value(v) => {
                if v != f.author {
                    keep(l, pinned);
                } else if pinned {
                    keep(author.clone(), true);
                }
                return;
            }
            Resolution::Divergent => ("divergent", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::SourceMasked => ("source_masked", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::PinEdited => ("pin_edited", &[Choice::Source, Choice::Live, Choice::Pin]),
            Resolution::Protected => ("protected", &[]),
        };
        match self.decisions.get(&address(id, Some(key))) {
            Some(c) if choices.contains(c) => match c {
                Choice::Source => {}
                Choice::Live => keep(l, false),
                Choice::Pin => keep(l, true),
            },
            _ => {
                let b = base.unwrap_or(&null).clone();
                self.conflict("E510", reason, id, Some(key), [&b, author, &l], choices);
            }
        }
    }
}

/// Input slots without trailing empty ones, which hosts do not report.
fn list(f: &Fields) -> Vec<Value> {
    let mut v: Vec<Value> = (0..).map_while(|i| f.get(&format!("in.{i}")).cloned()).collect();
    while v.last().is_some_and(Value::is_null) {
        v.pop();
    }
    v
}

pub fn merge(base: &Base, author: &Graph, live: &Snapshot, decisions: &Decisions, t: &Target) -> Res<Merged> {
    live.validate()?;
    if live.root != base.root || live.project != base.project {
        return Err(Diagnostic::error("E712", "the snapshot belongs to a different project or root"));
    }
    let kept = steady(author, Some(&base.author), live);
    // Switches that people move while they work say only how a new operator starts.
    let mut open = kept.clone();
    for n in open.nodes.iter_mut().filter(|n| live.by_id(&n.id).is_some()) {
        n.params.retain(|k, _| !t.is_personal(k));
    }
    let author = &open;
    let modern = base.modern(t);
    let base = modern.as_ref().unwrap_or(base);
    let ids = live.ids();
    let old = base.author.all_fields();
    let names = Names::new(base, live);
    fn called(g: &Graph) -> BTreeMap<&str, &str> {
        g.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect()
    }
    let (named, named_before) = (called(author), called(&base.author));
    // Only then does code of the program name operators otherwise than the network does.
    let other_names = [&named, &named_before].iter().any(|m| m.iter().any(|(id, n)| names.base.get(id).is_some_and(|b| b != n)));
    let mut m = Merge {
        base,
        decisions,
        pool: Interner::default(),
        conflicts: vec![],
        overrides: Overrides::default(),
        notes: vec![],
        previous: base.overrides.clone(),
        arrived: BTreeMap::new(),
        vacated: BTreeSet::new(),
    };
    m.relocate(author, live, &ids, t);
    // The author graph, and values that this merge has to restore.
    let mut program = author.clone();
    let mut deletes = BTreeSet::new();
    let null = Value::Null;
    for (at, n) in author.nodes.iter().enumerate() {
        let id = n.id.as_str();
        let mut want = author.fields(n);
        let shares = author.optimized.as_ref().and_then(|o| o.shared.get(id));
        let was = old.get(id);
        let confirmed = base.confirmed.get(id);
        let here = live.by_id(id);
        if base.overrides.tombstones.contains(id) && here.is_none() {
            if was == Some(&want) || decisions.get(id) == Some(&Choice::Live) {
                m.overrides.tombstones.insert(id.into());
            } else if decisions.get(id) != Some(&Choice::Source) {
                m.conflict("E510", "delete_edit", id, None, [&json!(was), &json!(want), &null], &[Choice::Source, Choice::Live]);
            }
            continue;
        }
        let (Some(b), Some(known)) = (confirmed, base.objects.get(id)) else {
            if let Some(o) = here {
                m.conflict("E712", "identity", id, None, [&null, &json!(want), &json!(live.fields(o, &ids, t))], &[]);
            } else if live.object(&n.name).is_some() {
                m.conflict("E510", "name_taken", id, Some("name"), [&null, &json!(n.name), &json!(n.name)], &[]);
            } else {
                for ((_, key), _) in m.arrived.clone().iter().filter(|x| x.0.0 == id) {
                    if let Some(a) = want.get(key) {
                        m.field(id, key, None, None, a, None);
                    }
                }
            }
            continue;
        };
        let Some(o) = here else {
            // The same name on another object is a substitution, not our operator.
            if live.objects.iter().any(|o| o.name == known.name) {
                m.conflict("E712", "identity", id, None, [&json!(known), &json!(want), &json!(live.object(&known.name))], &[]);
            } else if !live.complete {
                m.conflict("E702", "unobserved", id, None, [&json!(known), &json!(want), &null], &[]);
            } else if let Some(with) = shares.filter(|_| decisions.get(id) != Some(&Choice::Source)) {
                m.conflict("E521", "shared", id, None, [&json!(was), &json!(want), &null], &[Choice::Source, Choice::Live]);
                m.conflicts.last_mut().expect("just pushed").shares = with.clone();
            } else if was == Some(&want) || decisions.get(id) == Some(&Choice::Live) {
                m.overrides.tombstones.insert(id.into());
                m.notes.push(format!("{id} was deleted by hand; a tombstone keeps it deleted"));
            } else if decisions.get(id) != Some(&Choice::Source) {
                m.conflict("E510", "delete_edit", id, None, [&json!(was), &json!(want), &null], &[Choice::Source, Choice::Live]);
            }
            continue;
        };
        if o.handle != known.handle || o.handle.is_none() && !live.synthetic_identity {
            m.conflict("E712", "identity", id, None, [&json!(known.handle), &json!(want), &json!(o.handle)], &[]);
            continue;
        }
        let have = live.fields(o, &ids, t);
        let defaults = b.get("defaults_observed") == Some(&json!(true));
        // A base from before the switches says nothing about them, so what stands there now counts as unchanged.
        let was_set = |k: &str| crate::plan::switch(&known.flags, k).or_else(|| crate::plan::switch(&o.flags, k));
        let in_base = |k: &str| {
            b.get(k).cloned().or_else(|| was_set(k)).or_else(|| (k.starts_with("par.") && defaults).then(crate::plan::default_value))
        };
        // The operator belongs to the compiler, so a parameter that it set once and does not need now goes back.
        // Left alone, the old value would still take part in the result. So would a later block of a numbered list, such as one more channel.
        let mut returned = BTreeSet::new();
        let class = t.catalog.classes.get(&program.nodes[at].class);
        let later = |k: &str| class.is_some_and(|c| k.strip_prefix("par.").is_some_and(|p| c.params.block(p).is_some()));
        let all = author.generated.contains(id);
        {
            // The same holds for a manual value of such a parameter: it stays a visible override.
            let manual: Vec<String> = m.previous.fields.get(id).into_iter().flat_map(BTreeMap::keys).cloned().collect();
            for k in was
                .into_iter()
                .flat_map(Fields::keys)
                .chain(&manual)
                .filter(|k| k.starts_with("par.") && !tdc_ir::graph::is_state(&k["par.".len()..]) && (all || later(k)))
            {
                if !want.contains_key(k) {
                    want.insert(k.clone(), crate::plan::default_value());
                    returned.insert(k.clone());
                    program.nodes[at].params.insert(k["par.".len()..].into(), Driver::ResetToDefault);
                }
            }
        }
        let mut settled: BTreeSet<String> = m.vacated.iter().filter(|p| p.0 == id).map(|p| p.1.clone()).collect();
        if let Some(with) = shares {
            let keys: BTreeSet<&String> =
                want.keys().chain(have.keys()).filter(|k| k.starts_with("par.") || k.starts_with("in.")).collect();
            let empty = |v: Option<Value>, k: &str| v.or_else(|| k.starts_with("in.").then_some(Value::Null));
            let rows: Vec<_> = keys
                .iter()
                .map(|k| {
                    let seen = if k.starts_with("in.") { have.get(*k).cloned() } else { observed(o, &have, k) };
                    ((*k).clone(), [empty(in_base(k), k), want.get(*k).cloned(), empty(seen, k)])
                })
                .collect();
            for (k, v) in m.shared(id, with, &rows) {
                if let (Some(p), Some(v)) = (k.strip_prefix("par."), v)
                    && !want.contains_key(&k)
                {
                    let d = if v == crate::plan::default_value() { Driver::ResetToDefault } else { Driver::from_logical(&v) };
                    program.nodes[at].params.insert(p.into(), d);
                }
                settled.insert(k);
            }
        }
        let wires_settled = settled.iter().any(|k| k.starts_with("in."));
        let lists = [was.map(list), Some(list(b)), Some(list(&want)), Some(list(&have))];
        let lens: BTreeSet<usize> = lists.iter().flatten().map(Vec::len).collect();
        // Slots of an operator with a known input count keep their meaning when one is empty. In a
        // variadic list an insertion shifts the others, so lists of different length merge as a whole.
        let fixed = t.adapters.classes.get(&n.class).is_some_and(|k| k.max_inputs.is_some());
        // A manual order that was kept as a whole stays a whole.
        let whole = !fixed && (lens.len() > 1 || m.previous.get(id, INPUTS).is_some());
        let slots = if whole || wires_settled { 0 } else { lens.last().copied().unwrap_or(0) };
        let slot = |l: &Option<Vec<Value>>, i: usize| l.as_ref().map(|l| l.get(i).cloned().unwrap_or(Value::Null));
        for i in 0..slots {
            let [w0, b0, a1, l1] = [0, 1, 2, 3].map(|k| slot(&lists[k], i));
            m.field(id, &format!("in.{i}"), w0.as_ref(), b0.as_ref(), &a1.unwrap_or_default(), l1.as_ref());
        }
        if whole && !wires_settled {
            let [w0, b0, a1, l1] = lists.map(|l| l.map(Value::Array));
            // Wires that a person changed one by one are a manual list now, so a new list of the program does not replace them unasked.
            let one_by_one: Vec<(String, bool)> = (m.previous.fields.get(id).into_iter().flatten())
                .filter(|f| f.0.starts_with("in."))
                .map(|f| (f.0.clone(), f.1.pin))
                .collect();
            if !one_by_one.is_empty() {
                for k in &one_by_one {
                    m.previous.release(id, &k.0);
                }
                m.previous.set(id, INPUTS, b0.clone().unwrap_or_default(), one_by_one.iter().any(|k| k.1));
            }
            m.field(id, INPUTS, w0.as_ref(), b0.as_ref(), &a1.unwrap_or_default(), l1.as_ref());
        }
        for (key, a) in &want {
            if key.starts_with("in.") || settled.contains(key) {
                continue;
            }
            let default = crate::plan::default_value();
            let old = was.and_then(|w| w.get(key).or(returned.contains(key).then_some(&default)));
            let seen = observed(o, &have, key);
            // Only a request replaces the file of a component, so another one is no edit of a person. The program decides.
            let mut before = if key.strip_prefix("par.") == Some(tdc_ir::graph::TOX) { seen.clone() } else { in_base(key) };
            let mut seen = seen;
            let mut old = old.cloned();
            if key == "name" {
                // The folder of a name belongs to the component around, which has a name of its own.
                let home = container(id).and_then(|c| author.node(c)).map(|c| c.name.as_str());
                let same = |n: &BTreeMap<&str, &str>, v: Option<Value>| v.map(|v| Names::within(n, id, &v, home).unwrap_or(v));
                (old, before, seen) = (same(&named_before, old), same(&names.base, before), same(&names.live, seen));
            } else if m.previous.get(id, key).is_none()
                && let (Some(b), Some(l)) = (&before, &seen)
                && names.follows(id, b, l)
            {
                seen = before.clone();
            }
            let mut a = a.clone();
            if other_names && key != "name" {
                (old, a) = (old.map(|v| names.confirmed(id, &v, &named_before)), names.confirmed(id, &a, &named));
            }
            let (a, old) = (&a, old.as_ref());
            m.field(id, key, old, before.as_ref(), a, seen.as_ref());
        }
        for key in was.into_iter().flat_map(Fields::keys).filter(|k| !want.contains_key(*k) && !k.starts_with("in.") && !t.is_personal(k)) {
            m.notes.push(format!("{id}.{key} is released: the current value stays and may differ from a clean build"));
        }
    }
    for (id, was) in &old {
        if author.node(id).is_some() || base.overrides.tombstones.contains(id) {
            continue;
        }
        let (Some(o), Some(b)) = (live.by_id(id), base.confirmed.get(id)) else { continue };
        let mut have = live.fields(o, &ids, t);
        // What only follows from new names of others is no edit.
        for (k, v) in &mut have {
            let was = b.get(k);
            if k == "name" {
                let home = container(id).and_then(|c| names.base.get(c)).copied();
                *v = Names::within(&names.live, id, v, home).unwrap_or(std::mem::take(v));
            } else if was.is_some_and(|w| names.follows(id, w, v)) {
                *v = was.cloned().unwrap_or_default();
            }
        }
        let same = base.objects.get(id).is_some_and(|k| k.handle == o.handle);
        // A host does not report trailing empty slots, so an absent slot equals an empty one.
        // Canonical text makes 2 and 2.0 equal, as everywhere else.
        let at = |f: &Fields, k: &str| f.get(k).filter(|v| !(k.starts_with("in.") && v.is_null())).map(tdc_schema::canon::canonical);
        let edited = b.keys().chain(have.keys()).any(|k| k != "defaults_observed" && at(b, k) != at(&have, k));
        if !same {
            m.conflict("E712", "identity", id, None, [&json!(b), &null, &json!(have)], &[]);
        } else if edited
            && let choices = if author.optimized.as_ref().is_some_and(|x| x.moved.contains_key(id)) {
                // Only the optimizer has no use for it, so it can stay.
                &[Choice::Source, Choice::Live][..]
            } else {
                &[Choice::Source][..]
            }
            && decisions.get(id.as_str()) != Some(&Choice::Source)
        {
            m.conflict("E510", "delete_edit", id, None, [&json!(was), &null, &json!(have)], choices);
        } else {
            deletes.insert(id.clone());
        }
    }
    let graph = m.overrides.apply(&program);
    if m.conflicts.is_empty()
        && let Err(e) = graph.check(t)
    {
        // Independent edits can be valid alone and invalid together.
        let id = e.logical_path.clone().unwrap_or_default();
        m.conflict("E510", "invalid_result", &id, None, [&null, &json!(e.message), &null], &[]);
    }
    debug_assert_eq!(m.overrides.apply(&program), graph);
    Ok(Merged { graph, author: kept, overrides: m.overrides, conflicts: m.conflicts, deletes, notes: m.notes })
}
