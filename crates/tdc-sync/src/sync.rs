//! Three-way synchronization: author intent, confirmed base and live observation.
//! Every scalar decision is taken by the verified kernel function `resolve_field`.
use crate::plan::observed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_ir::graph::{Content, Driver, Fields, Graph, Node, Place, Wire};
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
        // Generated expressions print operator names, so a renamed source is printed again.
        let new: BTreeMap<String, String> = g.nodes.iter().map(|n| (n.id.clone(), n.name.clone())).collect();
        for d in g.nodes.iter_mut().flat_map(|n| n.params.values_mut()) {
            if let Driver::Expression { expr, reads, .. } = d {
                for r in reads.iter() {
                    if let (Some(a), Some(b)) = (old.get(r), new.get(r))
                        && a != b
                    {
                        *expr = expr.replace(&format!("op('{a}')"), &format!("op('{b}')"));
                    }
                }
            }
        }
        g
    }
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
                .map(|o| (ids[&o.name].clone(), Known { name: o.name.clone(), class: o.class.clone(), handle: o.handle.clone() }))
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
    let ids = live.ids();
    let old = base.author.all_fields();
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
        let in_base = |k: &str| b.get(k).cloned().or_else(|| (k.starts_with("par.") && defaults).then(crate::plan::default_value));
        // The operator belongs to the compiler, so a parameter that it set once and does not need now goes back.
        // Left alone, the old value would still take part in the result. So would a later block of a numbered list, such as one more channel.
        let mut returned = BTreeSet::new();
        let class = t.catalog.classes.get(&program.nodes[at].class);
        let later = |k: &str| class.is_some_and(|c| k.strip_prefix("par.").is_some_and(|p| c.params.block(p).is_some()));
        let all = author.generated.contains(id);
        {
            // The same holds for a manual value of such a parameter: it stays a visible override.
            let manual: Vec<String> = m.previous.fields.get(id).into_iter().flat_map(BTreeMap::keys).cloned().collect();
            for k in was.into_iter().flat_map(Fields::keys).chain(&manual).filter(|k| k.starts_with("par.") && (all || later(k))) {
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
        let whole = lens.len() > 1 && !fixed;
        let slots = if whole || wires_settled { 0 } else { lens.last().copied().unwrap_or(0) };
        let slot = |l: &Option<Vec<Value>>, i: usize| l.as_ref().map(|l| l.get(i).cloned().unwrap_or(Value::Null));
        for i in 0..slots {
            let [w0, b0, a1, l1] = [0, 1, 2, 3].map(|k| slot(&lists[k], i));
            m.field(id, &format!("in.{i}"), w0.as_ref(), b0.as_ref(), &a1.unwrap_or_default(), l1.as_ref());
        }
        if whole && !wires_settled {
            let [w0, b0, a1, l1] = lists.map(|l| l.map(Value::Array));
            m.field(id, INPUTS, w0.as_ref(), b0.as_ref(), &a1.unwrap_or_default(), l1.as_ref());
        }
        for (key, a) in &want {
            if key.starts_with("in.") || settled.contains(key) {
                continue;
            }
            let default = crate::plan::default_value();
            let old = was.and_then(|w| w.get(key).or(returned.contains(key).then_some(&default)));
            m.field(id, key, old, in_base(key).as_ref(), a, observed(o, &have, key).as_ref());
        }
        for key in was.into_iter().flat_map(Fields::keys).filter(|k| !want.contains_key(*k) && !k.starts_with("in.")) {
            m.notes.push(format!("{id}.{key} is released: the current value stays and may differ from a clean build"));
        }
    }
    for (id, was) in &old {
        if author.node(id).is_some() || base.overrides.tombstones.contains(id) {
            continue;
        }
        let (Some(o), Some(b)) = (live.by_id(id), base.confirmed.get(id)) else { continue };
        let have = live.fields(o, &ids, t);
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
    Ok(Merged { graph, overrides: m.overrides, conflicts: m.conflicts, deletes, notes: m.notes })
}
