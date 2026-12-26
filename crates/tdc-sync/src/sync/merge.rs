//! The walk of a merge over all operators of the program, the base and the network.
use super::fields::{Merge, Origins, Row, Values};
use super::names::Names;
use super::overrides::{INPUTS, others};
use super::sides::Sides;
use super::{Base, Choice, Decisions, Known, Merged, steady};
use crate::plan::{default_value, observed, split, switch};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot, local};
use tdc_ir::graph::{CONTROLS, Driver, EXTERNAL, Fields, Graph, Node, TOX, UNDER, Wire, container, is_custom, is_state, leaf};
use tdc_schema::canon::canonical;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

pub fn merge(base: &Base, author: &Graph, live: &Snapshot, decisions: &Decisions, t: &Target) -> Res<Merged> {
    live.validate()?;
    if live.root != base.root || live.project != base.project {
        return Err(Diagnostic::error("E712", "the snapshot belongs to a different project or root"));
    }
    let kept = steady(author, Some(&base.author), live);
    // Switches that people move while they work say only how a new operator starts.
    let mut open = kept.clone();
    let owned = live.owned();
    for n in open.nodes.iter_mut().filter(|n| owned.contains_key(n.id.as_str())) {
        n.params.retain(|k, _| !t.is_personal(k));
    }
    let modern = base.modern(t);
    let base = modern.as_ref().unwrap_or(base);
    let names = Names::new(base, &open, &owned);
    let sides = Sides { base, author: &open, live, t, ids: live.ids(), owned, old: base.author.all_fields(), names };
    let mut m = Merge::new(&sides, decisions);
    m.relocate();
    for (at, n) in open.nodes.iter().enumerate() {
        m.operator(at, n);
    }
    for (id, was) in &sides.old {
        m.dropped(id, was);
    }
    let lost = m.overrides.drop_lost(&m.program, live);
    m.notes.extend(lost);
    m.note_wires_of_others();
    let graph = m.overrides.apply_in(&m.program, live, t);
    if m.conflicts.is_empty()
        && let Err(e) = graph.check(t).and_then(|()| with_others(&graph, live, t).check_time(t))
    {
        // Independent edits can be valid alone and invalid together.
        let id = e.logical_path.clone().unwrap_or_default();
        let manual: Vec<String> = m.overrides.addresses(Some(&id)).or_else(|| m.overrides.addresses(None)).unwrap_or_default();
        m.conflict(
            "E510",
            "invalid_result",
            &id,
            None,
            Values { base: Value::Null, source: json!(e.message), live: json!({"manual": manual}) },
            &[],
        );
    }
    Ok(Merged { graph, author: kept, overrides: m.overrides, conflicts: m.conflicts, deletes: m.deletes, notes: m.notes })
}

/// The graph with the operators of others through which something flows into it, so that a loop through them is seen as well.
fn with_others(g: &Graph, live: &Snapshot, t: &Target) -> Graph {
    let mut g = g.clone();
    let ids = live.ids();
    let mut open: Vec<String> = g.externals.keys().cloned().collect();
    let mut seen: BTreeSet<String> = open.iter().cloned().collect();
    while let Some(name) = open.pop() {
        let Some(o) = live.object(&name).filter(|o| live.by_logical(o).is_none()) else { continue };
        let lead =
            |w: Wire| Wire { src: ids.get(local(&w.src, &live.root)).cloned().unwrap_or_else(|| format!("{EXTERNAL}{}", w.src)), ..w };
        let inputs: Vec<Option<Wire>> = o.wires().map(|w| w.map(lead)).collect();
        for n in inputs.iter().flatten().filter_map(|w| w.src.strip_prefix(EXTERNAL)) {
            if seen.insert(n.into()) {
                open.push(n.into());
            }
        }
        let family = t.catalog.classes.get(&o.class).map_or(String::new(), |c| c.family.clone());
        g.nodes.push(Node {
            id: format!("{EXTERNAL}{name}"),
            name,
            class: o.class.clone(),
            family,
            state_id: None,
            position: [0, 0],
            inputs,
            params: BTreeMap::new(),
            content: None,
            after: vec![],
            effects: vec![],
        });
    }
    g
}

/// An operator that the program, the base and the network have.
struct Present<'a> {
    id: &'a str,
    /// Its place among the operators of the program.
    at: usize,
    node: &'a Node,
    known: &'a Known,
    object: &'a Object,
    /// Fields in the confirmed program, in the base, in the network and in the new program.
    was: Option<&'a Fields>,
    confirmed: &'a Fields,
    have: Fields,
    want: Fields,
}

impl Present<'_> {
    fn in_base(&self, k: &str) -> Option<Value> {
        let defaults = self.confirmed.get("defaults_observed") == Some(&json!(true));
        // A base from before the switches says nothing about them, so what stands there now counts as unchanged.
        let was_set = || switch(&self.known.flags, &self.known.looks, k).or_else(|| switch(&self.object.flags, &self.object.looks, k));
        self.confirmed.get(k).cloned().or_else(was_set).or_else(|| (k.starts_with("par.") && defaults).then(default_value))
    }

    /// Every parameter and input.
    fn rows(&self) -> Vec<Row> {
        let keys: BTreeSet<&String> =
            self.want.keys().chain(self.have.keys()).filter(|k| k.starts_with("par.") || k.starts_with("in.")).collect();
        let row = |key: &String| {
            let (base, live) = if key.starts_with("in.") {
                (self.in_base(key).or(Some(Value::Null)), self.have.get(key).cloned().or(Some(Value::Null)))
            } else {
                (self.in_base(key), observed(self.object, &self.have, key))
            };
            Row { key: key.clone(), base, author: self.want.get(key).cloned(), live }
        };
        keys.into_iter().map(row).collect()
    }
}

impl<'a> Merge<'a> {
    /// Says where the program reads an operator of somebody else because a person led a wire that way.
    fn note_wires_of_others(&mut self) {
        let fields = self.overrides.fields.iter().flat_map(|(id, f)| f.iter().map(move |(k, o)| (id, k, o)));
        let wires = fields.filter(|x| x.1 == INPUTS || x.1.starts_with("in."));
        let notes: Vec<String> = wires
            .flat_map(|(id, k, o)| others(&o.value).into_iter().map(move |n| (id, k, n)))
            .filter(|x| !self.sides.author.externals.contains_key(&x.2))
            .map(|(id, k, n)| format!("{id}#{k} reads {n}, which somebody put there; the program does not manage it, and the wire stays"))
            .collect();
        self.notes.extend(notes);
    }

    fn chose(&self, id: &str, c: Choice) -> bool {
        self.decisions.get(id) == Some(&c)
    }

    /// An operator of the program.
    fn operator(&mut self, at: usize, n: &'a Node) {
        let s = self.sides;
        let id = n.id.as_str();
        let want = s.author.fields(n);
        let here = s.owned.get(id).copied();
        if s.base.overrides.tombstones.contains(id) && here.is_none() {
            // The note about it was given when the tombstone was made.
            let _stays_deleted = self.deleted_by_hand(id, &want);
            return;
        }
        let (Some(confirmed), Some(known)) = (s.base.confirmed.get(id), s.base.objects.get(id)) else {
            self.unconfirmed(n, &want, here);
            return;
        };
        let Some(object) = here else {
            self.missing(id, known, &want);
            return;
        };
        if object.handle != known.handle || object.handle.is_none() && !s.live.synthetic_identity {
            let v = Values { base: json!(known.handle), source: json!(want), live: json!(object.handle) };
            self.conflict("E712", "identity", id, None, v, &[]);
            return;
        }
        let have = s.live.fields(object, &s.ids, s.t);
        self.present(Present { id, at, node: n, known, object, was: s.old.get(id), confirmed, have, want });
    }

    /// The program still has an operator that a person deleted. Returns whether it stays deleted.
    #[must_use]
    fn deleted_by_hand(&mut self, id: &str, want: &Fields) -> bool {
        let was = self.sides.old.get(id);
        if self.chose(id, Choice::Source) {
            return false;
        }
        if was == Some(want) || self.chose(id, Choice::Live) {
            self.overrides.tombstones.insert(id.into());
            return true;
        }
        let v = Values { base: json!(was), source: json!(want), live: Value::Null };
        self.conflict("E510", "delete_edit", id, None, v, &[Choice::Source, Choice::Live]);
        false
    }

    /// The base does not know the operator, so it has to be new in the network as well.
    fn unconfirmed(&mut self, n: &Node, want: &Fields, here: Option<&Object>) {
        let (s, id) = (self.sides, n.id.as_str());
        if n.params.get(UNDER) == Some(&Driver::KeepObserved) && here.is_none() {
            self.notes.push(format!(
                "{id} is new, so `:under (keep-observed)` finds no wire to keep; name the component above it with `:under (ref ...)`"
            ));
        }
        if let Some(o) = here {
            let v = Values { base: Value::Null, source: json!(want), live: json!(s.live.fields(o, &s.ids, s.t)) };
            self.conflict("E712", "identity", id, None, v, &[]);
            return;
        }
        if s.live.object(&n.name).is_some() {
            let o = s.live.object(&n.name).expect("just seen");
            let who = |name: &str, class: &str| json!({"name": name, "class": class});
            let v = Values { base: Value::Null, source: who(&n.name, &n.class), live: who(&o.name, &o.class) };
            self.conflict("E510", "name_taken", id, Some("name"), v, &[]);
            return;
        }
        let arrived: Vec<String> = self.arrived.keys().filter(|p| p.0 == id).map(|p| p.1.clone()).collect();
        for key in arrived {
            if let Some(a) = want.get(&key) {
                self.field(id, &key, Origins::default(), a);
            }
        }
    }

    /// The operator was confirmed, and the network does not show it any more.
    fn missing(&mut self, id: &str, known: &Known, want: &Fields) {
        let s = self.sides;
        // The same name on another object is a substitution, not our operator.
        if let Some(other) = s.live.object(&known.name) {
            let v = Values { base: json!(known), source: json!(want), live: json!(other) };
            self.conflict("E712", "identity", id, None, v, &[]);
        } else if !s.live.complete {
            let v = Values { base: json!(known), source: json!(want), live: Value::Null };
            self.conflict("E702", "unobserved", id, None, v, &[]);
        } else if let Some(with) = s.shares(id).filter(|_| !self.chose(id, Choice::Source)) {
            let v = Values { base: json!(s.old.get(id)), source: json!(want), live: Value::Null };
            self.conflict("E521", "shared", id, None, v, &[Choice::Source, Choice::Live]).shares = with.clone();
        } else if self.deleted_by_hand(id, want) {
            let copy = |o: &&Object| s.live.by_logical(o).is_none() && o.class == known.class && o.opaque["claim"].is_string();
            let moved = s.live.objects.iter().filter(copy).find(|o| leaf(&o.name) == leaf(&known.name));
            self.notes.push(match moved {
                Some(o) => format!(
                    "{id} is not there any more, and {} is a copy of it: TouchDesigner cannot move an operator, only copy it. To go on with that one, put it there in the program too and take it over: `tdl plan --adopt {}`",
                    o.name, o.name
                ),
                None => format!("{id} was deleted by hand; a tombstone keeps it deleted. `tdl sync resolve {id} source` makes it again with the next send"),
            });
        }
    }

    fn present(&mut self, mut x: Present) {
        let returned = self.take_back(&mut x);
        let settled = self.settle(&x);
        if !settled.iter().any(|k| k.starts_with("in.")) {
            self.wires(&x);
        }
        for key in x.want.keys().filter(|k| !k.starts_with("in.") && !settled.contains(*k)) {
            self.single(&x, key, returned.contains(key));
        }
        self.note_resets(&x, &returned);
        let reset = |k: &str| k.strip_prefix("par.").is_some_and(|p| matches!(x.node.params.get(p), Some(Driver::ResetToDefault)));
        let left = |k: &&String| !x.want.contains_key(*k) && !k.starts_with("in.") && !self.sides.t.is_personal(k) && !reset(k);
        for key in x.was.into_iter().flat_map(Fields::keys).filter(left) {
            self.notes.push(format!("{}.{key} is released: the current value stays and may differ from a clean build", x.id));
        }
    }

    /// What the confirmed program set and the new one does not name goes back to its default, or the network would differ from one that is built
    /// anew. A parameter of an operator that the compiler made, a later block of a numbered list, such as one more channel, and the component above
    /// are always taken back, so an edit of them is a conflict or an override. Every other parameter goes back only while nobody touched it.
    fn take_back(&mut self, x: &mut Present) -> BTreeSet<String> {
        let s = self.sides;
        let class = s.t.catalog.classes.get(&x.node.class);
        let all = s.author.generated.contains(x.id);
        // A wire from top to bottom goes like every other wire.
        let ours = |p: &str| p == UNDER || !is_state(p) && (all || class.is_some_and(|c| c.params.block(p).is_some()));
        // The same holds for a manual value of such a parameter: it stays a visible override.
        let manual = self.previous.fields.get(x.id).into_iter().flat_map(BTreeMap::keys);
        let mut returned = BTreeSet::new();
        let mut own = x.node.own_params();
        own.extend(s.t.custom(&x.node.class));
        for k in x.was.into_iter().flat_map(Fields::keys).chain(manual) {
            let Some(p) = k.strip_prefix("par.").filter(|_| !x.want.contains_key(k)) else { continue };
            let goes = match x.node.params.get(p) {
                Some(Driver::KeepObserved) => false,
                _ if ours(p) => true,
                Some(_) => false,
                // One that the program does not define any more goes as a whole, which its list says.
                None if is_custom(p) && !x.node.params.contains_key(TOX) => {
                    tdc_schema::controls::find(&own, p).is_some() && self.untouched(x, k)
                }
                None => (p == CONTROLS || class.is_some_and(|c| c.params.contains_key(p))) && self.untouched(x, k),
            };
            if goes {
                x.want.insert(k.clone(), default_value());
                returned.insert(k.clone());
                self.program.nodes[x.at].params.insert(p.into(), Driver::ResetToDefault);
            }
        }
        returned
    }

    /// Whether a field still holds what the confirmed program had set there, and a read-back could show that it went back to the default.
    fn untouched(&self, x: &Present, key: &str) -> bool {
        let names = &self.sides.names;
        let set = x.was.and_then(|w| w.get(key)).map(|v| names.confirmed(x.id, v, &names.before));
        let (Some(set), Some(base), Some(live)) = (set, x.in_base(key), observed(x.object, &x.have, key)) else { return false };
        let same = |a: &Value, b: &Value| canonical(a) == canonical(b);
        x.object.defaults_observed
            && self.previous.get(x.id, key).is_none()
            && same(&set, &base)
            && (same(&base, &live) || names.follows(x.id, &base, &live))
    }

    /// Says which parameters of an operator of the program go back to their defaults, and from which value.
    fn note_resets(&mut self, x: &Present, returned: &BTreeSet<String>) {
        if self.sides.author.generated.contains(x.id) {
            return;
        }
        for key in returned {
            let open = self.conflicts.iter().any(|c| c.id == x.id && c.field.as_ref() == Some(key));
            let live = observed(x.object, &x.have, key).filter(|v| *v != default_value());
            if let Some(v) = live.filter(|_| !open && self.overrides.get(x.id, key).is_none()) {
                let (mode, value) = split(Some(&v));
                let p = key.trim_start_matches("par.");
                if p == UNDER {
                    self.notes.push(format!(
                        "{} leaves the component above it, {value}, because the program does not set `:under` any more; `:under (keep-observed)` keeps the wire",
                        x.id
                    ));
                    continue;
                }
                self.notes.push(format!(
                    "{}.{p} goes back to its default, because the program does not set it any more; it was {mode} {value}",
                    x.id
                ));
            }
        }
    }

    /// Fields that need no decision of their own any more: they left the operator, or belong to an edit of a shared one.
    fn settle(&mut self, x: &Present) -> BTreeSet<String> {
        let mut settled: BTreeSet<String> = self.vacated.iter().filter(|p| p.0 == x.id).map(|p| p.1.clone()).collect();
        let Some(with) = self.sides.shares(x.id) else { return settled };
        for (k, v) in self.shared(x.id, with, &x.rows()) {
            if let (Some(p), Some(v)) = (k.strip_prefix("par."), v)
                && !x.want.contains_key(&k)
            {
                let d = if v == default_value() { Driver::ResetToDefault } else { Driver::from_logical(&v) };
                self.program.nodes[x.at].params.insert(p.into(), d);
            }
            settled.insert(k);
        }
        settled
    }

    /// Inputs, one by one or as a whole list.
    fn wires(&mut self, x: &Present) {
        let lists = [x.was.map(list), Some(list(x.confirmed)), Some(list(&x.have)), Some(list(&x.want))];
        let lens: BTreeSet<usize> = lists.iter().flatten().map(Vec::len).collect();
        // Slots of an operator with a known input count keep their meaning when one is empty. In a
        // variadic list an insertion shifts the others, so lists of different length merge as a whole.
        let fixed = self.sides.t.adapters.classes.get(&x.node.class).is_some_and(|k| k.max_inputs.is_some());
        // A manual order that was kept as a whole stays a whole.
        if !fixed && (lens.len() > 1 || self.previous.get(x.id, INPUTS).is_some()) {
            let [old, base, live, a] = lists.map(|l| l.map(Value::Array));
            self.gather_wires(x.id, base.as_ref());
            self.field(x.id, INPUTS, Origins { old, base, live }, &a.unwrap_or_default());
            return;
        }
        for i in 0..lens.last().copied().unwrap_or(0) {
            let [old, base, live, a] = lists.each_ref().map(|l| l.as_ref().map(|l| l.get(i).cloned().unwrap_or(Value::Null)));
            self.field(x.id, &format!("in.{i}"), Origins { old, base, live }, &a.unwrap_or_default());
        }
    }

    /// Wires that a person changed one by one are a manual list now, so a new list of the program does not replace them unasked.
    fn gather_wires(&mut self, id: &str, base: Option<&Value>) {
        let manual = self.previous.fields.get(id).into_iter().flatten().filter(|f| f.0.starts_with("in."));
        let one_by_one: Vec<(String, bool)> = manual.map(|f| (f.0.clone(), f.1.pin)).collect();
        if one_by_one.is_empty() {
            return;
        }
        for (key, _) in &one_by_one {
            self.previous.release(id, key);
        }
        self.previous.set(id, INPUTS, base.cloned().unwrap_or_default(), one_by_one.iter().any(|k| k.1));
    }

    /// A field with one value. `returned` says that the compiler does not need it any more.
    fn single(&mut self, x: &Present, key: &str, returned: bool) {
        let (names, id) = (&self.sides.names, x.id);
        if let Some(why) = x.object.unread().filter(|_| key == "content") {
            // Not the same as unchanged: somebody put more there than a snapshot holds, and nobody can say what would be lost.
            let v = Values { base: x.in_base(key).unwrap_or_default(), source: x.want[key].clone(), live: json!({"unread": why}) };
            self.conflict("E510", "unreadable", id, Some(key), v, &[]);
            return;
        }
        let old = x.was.and_then(|w| w.get(key).cloned().or_else(|| returned.then(default_value)));
        let mut live = observed(x.object, &x.have, key);
        // Only a request replaces the file of a component, so another one is no edit of a person. The program decides.
        let base = if key.strip_prefix("par.") == Some(TOX) { live.clone() } else { x.in_base(key) };
        let a = &x.want[key];
        if key == "name" {
            // The folder of a name belongs to the component around, which has a name of its own.
            let home = container(id).and_then(|c| names.program.get(c)).copied();
            let same = |n: &BTreeMap<&str, &str>, v: Option<Value>| v.map(|v| Names::within(n, id, &v, home).unwrap_or(v));
            let from = Origins { old: same(&names.before, old), base: same(&names.base, base), live: same(&names.live, live) };
            self.field(id, key, from, a);
            return;
        }
        if self.previous.get(id, key).is_none()
            && let (Some(b), Some(l)) = (&base, &live)
            && names.follows(id, b, l)
        {
            live = base.clone();
        }
        let (old, a) = (old.map(|v| names.confirmed(id, &v, &names.before)), names.confirmed(id, a, &names.program));
        self.field(id, key, Origins { old, base, live }, &a);
    }

    /// An operator of the confirmed program. It goes if the new program does not have it and nobody edited it.
    fn dropped(&mut self, id: &str, was: &Fields) {
        let s = self.sides;
        if s.names.program.contains_key(id) || s.base.overrides.tombstones.contains(id) {
            return;
        }
        let (Some(o), Some(b)) = (s.owned.get(id).copied(), s.base.confirmed.get(id)) else { return };
        let have = s.under_old_names(id, o, b);
        if s.base.objects.get(id).is_none_or(|k| k.handle != o.handle) {
            let v = Values { base: json!(b), source: Value::Null, live: json!(have) };
            self.conflict("E712", "identity", id, None, v, &[]);
            return;
        }
        if differ(b, &have) && !self.chose(id, Choice::Source) {
            // Only the optimizer has no use for it, so it can stay.
            let combined = s.author.optimized.as_ref().is_some_and(|x| x.moved.contains_key(id));
            let choices: &[Choice] = if combined { &[Choice::Source, Choice::Live] } else { &[Choice::Source] };
            let v = Values { base: json!(was), source: Value::Null, live: json!(have) };
            self.conflict("E510", "delete_edit", id, None, v, choices);
            return;
        }
        self.deletes.insert(id.into());
    }
}

/// Whether a person changed anything since the network was confirmed.
fn differ(confirmed: &Fields, have: &Fields) -> bool {
    // A host does not report trailing empty slots, so an absent slot equals an empty one.
    // Canonical text makes 2 and 2.0 equal, as everywhere else.
    let at = |f: &Fields, k: &str| f.get(k).filter(|v| !(k.starts_with("in.") && v.is_null())).map(canonical);
    // An older bridge told the content of few operators, so nobody knows what stood there.
    let told = |k: &str| k != "defaults_observed" && (k != "content" || confirmed.contains_key(k));
    confirmed.keys().chain(have.keys()).any(|k| told(k) && at(confirmed, k) != at(have, k))
}

/// Input slots without trailing empty ones, which hosts do not report.
fn list(f: &Fields) -> Vec<Value> {
    let mut v: Vec<Value> = (0..).map_while(|i| f.get(&format!("in.{i}")).cloned()).collect();
    while v.last().is_some_and(Value::is_null) {
        v.pop();
    }
    v
}
