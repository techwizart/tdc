//! The last confirmed state: how it is made after a read-back, and how it moves to another session.
use super::Overrides;
use super::overrides::set_field;
use crate::plan::{default_value, observed};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot, bound, local, opaque_bind};
use tdc_ir::graph::{EXTERNAL, FLAG, Fields, Graph, LogicalDriver, Node};
use tdc_schema::canon::canonical;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    pub class: String,
    pub handle: Option<String>,
    /// Switches at the read-back, also those that the program does not manage. A program that names one later can tell then whether a
    /// person moved it in between.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flags: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub looks: BTreeMap<String, String>,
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
    /// Earlier versions kept a list or a pattern as one reference to an operator with that strange name, and a bind to an operator outside as
    /// something that nobody understands. Read again today, the same text has another form, which must not look like an edit.
    pub(super) fn modern(&self, t: &Target) -> Option<Base> {
        let ids: BTreeMap<&str, &str> = self.objects.iter().map(|(id, k)| (k.name.as_str(), id.as_str())).collect();
        let seen = self.confirmed.iter().flat_map(|(id, f)| f.iter().map(move |(k, v)| (id, k, v)));
        let confirmed: Vec<_> = seen.filter_map(|(id, k, v)| Some((id, k, self.modern_value(&ids, id, k, v, t)?))).collect();
        let manual = self.overrides.fields.iter().flat_map(|(id, f)| f.iter().map(move |(k, o)| (id, k, o)));
        let overrides: Vec<_> =
            manual.filter_map(|(id, k, o)| Some((id, k, self.modern_value(&ids, id, k, &o.value, t)?, o.pin))).collect();
        if confirmed.is_empty() && overrides.is_empty() {
            return None;
        }
        let mut b = self.clone();
        for (id, k, v) in confirmed {
            b.confirmed.entry(id.clone()).or_default().insert(k.clone(), v);
        }
        for (id, k, v, pin) in overrides {
            b.overrides.set(id, k, v, pin);
        }
        Some(b)
    }

    /// The present form of such a value, if it is one. `ids` are the operators by name.
    fn modern_value(&self, ids: &BTreeMap<&str, &str>, id: &str, key: &str, v: &Value, t: &Target) -> Option<Value> {
        let v = LogicalDriver::read(v)?;
        if let Some(expr) = opaque_bind(&v) {
            let known = |n: &str| ids.get(local(n, &self.root)).map(|i| i.to_string());
            let (target, param) = bound(&self.objects.get(id)?.name, &expr, &known)?;
            return Some(LogicalDriver::Bind { target, param }.json());
        }
        let LogicalDriver::Reference { target } = &v else { return None };
        let text = target.strip_prefix(EXTERNAL)?;
        let class = &self.objects.get(id)?.class;
        if !t.several(class, key.strip_prefix("par.")?) {
            return None;
        }
        if tdc_schema::resolve::is_pattern(text) {
            return Some(LogicalDriver::Constant { value: json!(text) }.json());
        }
        let one = |w: &str| {
            let w = local(w, &self.root);
            ids.get(w).map_or_else(|| format!("{EXTERNAL}{w}"), |i| i.to_string())
        };
        let all: Vec<String> = text.split_whitespace().map(one).collect();
        (all.len() > 1).then(|| LogicalDriver::References { targets: all }.json())
    }

    pub fn confirm(author: &Graph, overrides: &Overrides, live: &Snapshot, t: &Target) -> Base {
        let ids = live.ids();
        // An operator that carries our tag but is not part of the program stays unknown, so a later program
        // cannot take it over silently.
        let program = overrides.apply(author);
        let known: BTreeSet<&str> = program.nodes.iter().map(|n| n.id.as_str()).collect();
        let managed: Vec<&Object> = live.objects.iter().filter(|o| known.contains(ids[&o.name].as_str())).collect();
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
                        Known {
                            name: o.name.clone(),
                            class: o.class.clone(),
                            handle: o.handle.clone(),
                            flags: o.flags.clone(),
                            looks: o.looks.clone(),
                        },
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
        let mut b = base.cloned().unwrap_or_else(|| {
            let none = Graph {
                nodes: vec![],
                outputs: vec![],
                generated: BTreeSet::new(),
                edges: BTreeSet::new(),
                ordered: BTreeSet::new(),
                ..author.clone()
            };
            Base { overrides: overrides.clone(), ..Base::confirm(&none, &Overrides::default(), live, t) }
        });
        let mut found = false;
        for n in &author.nodes {
            let Some(o) = live.by_id(&n.id).filter(|o| o.handle.is_some() && o.handle.as_ref() == made.get(&n.id)) else { continue };
            let Some(want) = result.get(&n.id).filter(|_| !b.objects.contains_key(&n.id)) else { continue };
            let (node, mut seen) = as_far_as_set(n, o, want, live.fields(o, &ids, t));
            let name = want.get("name").and_then(Value::as_str).unwrap_or(&o.name).to_string();
            seen.insert("name".into(), json!(name));
            seen.insert("defaults_observed".into(), json!(o.defaults_observed));
            b.confirmed.insert(n.id.clone(), seen);
            b.objects.insert(
                n.id.clone(),
                Known { name, class: o.class.clone(), handle: o.handle.clone(), flags: o.flags.clone(), looks: o.looks.clone() },
            );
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

    /// Whether nothing of the confirmed network is left: somebody emptied the component, or the host project was opened without saving. One
    /// missing operator is a decision of a person, a missing network is none.
    pub fn lost(&self, live: &Snapshot) -> bool {
        !self.objects.is_empty() && live.complete && live.objects.is_empty()
    }

    /// Whether a person changed a setting of an operator that the program does not control.
    pub(super) fn by_hand(&self, n: &Node, want: &Fields) -> bool {
        let Some(have) = self.confirmed.get(&n.id) else { return false };
        let default = default_value();
        let factory = self.factory.get(&n.class);
        let keys = have.keys().chain(factory.into_iter().flat_map(Fields::keys));
        let same = |k: &String| have.get(k).unwrap_or(&default) == factory.and_then(|f| f.get(k)).unwrap_or(&default);
        keys.filter(|k| k.starts_with("par.") && !want.contains_key(*k)).any(|k| !same(k))
    }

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
            k.handle = self.handle_now(id, k, live, replaced.contains(id))?;
        }
        b.session = live.session.clone();
        Ok(b)
    }

    /// The handle that a confirmed operator has in `live`, or none if it was deleted. Fails where it is not surely the same operator.
    fn handle_now(&self, id: &str, k: &Known, live: &Snapshot, replaced: bool) -> Res<Option<String>> {
        let deny = |m: String| Diagnostic::error("E712", m).path(id);
        let Some(o) = live.by_id(id) else {
            // Present but no longer ours is not the same as deleted.
            if live.objects.iter().any(|o| o.name == k.name || o.handle.is_some() && o.handle == k.handle) {
                return Err(deny(format!("ownership of {id} is not confirmed any more")));
            }
            // The snapshot is complete, so the operator was deleted. The merge decides what that means.
            return Ok(None);
        };
        if live.session == self.session && o.handle != k.handle && !replaced {
            return Err(deny(format!("{id} was replaced by another object in the same session"))
                .fix(format!("inspect the operator, then accept it with --replaced {id}"), None));
        }
        if o.class != k.class || o.handle.is_none() {
            return Err(deny(format!("{id} changed its class or has no handle")));
        }
        Ok(o.handle.clone())
    }
}

/// How far an interrupted request got with a new operator: the program with what still rests, and the observation with what somebody edited since.
fn as_far_as_set(n: &Node, o: &Object, want: &Fields, have: Fields) -> (Node, Fields) {
    let same = |a: Option<&Value>, b: &Value| a.is_some_and(|a| canonical(a) == canonical(b));
    let (mut node, mut seen) = (n.clone(), have.clone());
    for (k, w) in want.iter().filter(|x| x.0 != "class" && x.0 != "name") {
        let now = observed(o, &have, k);
        if same(now.as_ref(), w) {
            continue;
        }
        let rest = match k.split_once('.') {
            // Nobody knows how the switches of a new operator stood, so the program decides.
            Some(("par", p)) if p.starts_with(FLAG) => now.clone().unwrap_or_default(),
            Some(("par", _)) => default_value(),
            Some(_) => Value::Null,
            // Some operators come with a text of TouchDesigner. Nobody can tell that from an edit, and the program was to replace it anyway.
            None => now.clone().unwrap_or_else(|| json!("")),
        };
        if now.is_some() && !same(now.as_ref(), &rest) {
            seen.insert(k.clone(), w.clone());
        } else if let Some(p) = k.strip_prefix("par.") {
            node.params.remove(p);
        } else {
            set_field(&mut node, k, &rest);
        }
    }
    (node, seen)
}
