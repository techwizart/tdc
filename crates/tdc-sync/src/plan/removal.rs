//! What may go: who uses an operator, what the host put next to it, and what therefore disappears with it or keeps it.
use super::{Plan, Request};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Ids, Object, Snapshot, owner_tag};
use tdc_ir::graph::{Driver, Node, UNDER, folder_of, leaf};
use tdc_ir::kernel::own::{Gift, Given, gift};
use tdc_schema::canon::digest;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// Operators that the host docked at `o` on its own and that disappear together with it, such as the help texts of a shader.
pub(super) fn companions(live: &Snapshot, o: &Object) -> Vec<String> {
    let home = o.name.rsplit_once('/').map_or(String::new(), |(h, _)| format!("{h}/"));
    let docked = o.opaque["docked"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|d| format!("{home}{d}"));
    docked.filter(|n| live.object(n).is_some_and(|x| x.logical_id.is_none())).collect()
}

/// Contents that go with the operators that a plan removes, so that the host refuses if somebody writes there in the meantime. A table that `writes`
/// does not name as one of the program is left out, because scripts fill such tables all the time.
pub fn guard_contents(p: &mut Plan, live: &Snapshot, writes: impl Fn(&str) -> bool, t: &Target) {
    for id in &p.removed {
        let Some((o, c)) = live.by_id(id).zip(p.preconditions.get_mut(id)) else { continue };
        let docked = companions(live, o);
        for x in live.objects.iter().filter(|x| x.name == o.name || docked.contains(&x.name)) {
            let filled = t.text(&x.class).is_some_and(|k| k.table) && !(x.name == o.name && writes(id));
            if x.content.is_some() && !filled {
                c.content.insert(x.name.clone(), digest(&json!(x.content)));
            }
        }
    }
}

/// Said of an operator that looks like one of the host itself, while its identity is not known in this session.
pub(super) const UNKNOWN: &str = "since the project was opened again nobody can tell whether TouchDesigner or a person made it";

/// Facts about an operator that the host put into a component. Its neighbors of the same origin go together with it, so they are no users.
pub(super) fn given(r: &Request, x: &Object, asked: bool, leaves: bool) -> Given {
    let live = r.live;
    let same = |y: &Object| folder_of(&y.name) == folder_of(&x.name) && y.logical_id.is_none() && y.opaque["factory"] == "untouched";
    let neighbors: BTreeSet<String> = live.objects.iter().filter(|y| same(y)).map(|y| format!("{}/{}", live.root, y.name)).collect();
    let outside = x.consumers.as_ref().is_none_or(|c| c.iter().any(|c| !neighbors.contains(c)));
    // The host counts only users outside of the program.
    let inside = live.objects.iter().any(|y| {
        let Some(id) = y.logical_id.as_ref().filter(|i| !r.deletes.contains(*i)) else { return false };
        let own = r.graph.node(id);
        let stays = |k: &String| own.is_none_or(|n| of_a_person(n, k));
        y.params.iter().filter(|p| stays(p.0)).any(|p| names(p.1, &x.name, &live.root))
    });
    let used = outside || inside || r.graph.externals.contains_key(&x.name);
    Given { fresh: false, untouched: x.opaque["factory"] == "untouched", used, asked, leaves }
}

/// Whether a value of an operator of the program belongs to a person: the program does not name it, or says that it stays as it is.
fn of_a_person(n: &Node, field: &str) -> bool {
    n.params.get(field).is_none_or(|d| *d == Driver::KeepObserved)
}

/// Whether the driver of a parameter refers to this operator. Code may spell the path in many ways, so there its last part is enough.
fn names(v: &Value, name: &str, root: &str) -> bool {
    let code = |s: &str| words(s).any(|w| w == leaf(name));
    v["value"].as_str().is_some_and(|s| s.split_whitespace().any(|w| w == name || w == format!("{root}/{name}")))
        || v["expr"].as_str().is_some_and(code)
}

pub(super) fn companions_of_all(live: &Snapshot) -> BTreeSet<String> {
    live.objects.iter().filter(|o| o.logical_id.is_some()).flat_map(|o| companions(live, o)).collect()
}

/// Operators that the host put into this component when it was made, as long as nobody changed or uses them. They disappear together with it.
pub(super) fn factory(r: &Request, o: &Object) -> Vec<String> {
    let goes = |x: &Object| gift(given(r, x, false, true)).0 == Gift::Goes;
    let inside = |x: &&Object| x.logical_id.is_none() && folder_of(&x.name) == o.name && x.opaque["factory"].is_string() && goes(x);
    r.live.objects.iter().filter(inside).map(|x| x.name.clone()).collect()
}

/// What the operators that stay say about others, gathered once for all removals of a plan. Every entry leads to the first operator of the snapshot
/// that says it, by its place there.
pub(super) struct Uses<'a> {
    /// Texts of operators that the program did not make, and the words in them.
    foreign: BTreeMap<&'a str, usize>,
    /// What our operators stand under, by a wire that the program leaves to a person.
    under: BTreeMap<&'a str, usize>,
    /// Names in values that the program leaves to a person, and the words of such code, with the parameter.
    values: BTreeMap<&'a str, (usize, &'a str)>,
    code: BTreeMap<&'a str, (usize, &'a str)>,
    /// Operators that stay, by every component around them.
    inside: BTreeMap<&'a str, usize>,
}

impl<'a> Uses<'a> {
    pub(super) fn new(r: &Request<'a>, ids: &Ids, along: &BTreeSet<String>) -> Uses<'a> {
        let (live, graph) = (r.live, r.graph);
        let nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut u = Uses {
            foreign: BTreeMap::new(),
            under: BTreeMap::new(),
            values: BTreeMap::new(),
            code: BTreeMap::new(),
            inside: BTreeMap::new(),
        };
        for (i, x) in live.objects.iter().enumerate() {
            if !along.contains(&x.name) && live.by_logical(x).is_none() {
                for s in texts(x) {
                    std::iter::once(s).chain(words(s)).for_each(|w| _ = u.foreign.entry(w).or_insert(i));
                }
            }
            let ours = x.logical_id.as_deref().filter(|id| !r.deletes.contains(*id)).and_then(|id| nodes.get(id));
            for (k, v) in x.params.iter().filter(|(k, _)| ours.is_some_and(|n| of_a_person(n, k))) {
                let (value, expr) = (v["value"].as_str(), v["expr"].as_str());
                if let Some(home) = value.filter(|_| k == UNDER) {
                    u.under.entry(home).or_insert(i);
                }
                value.into_iter().flat_map(str::split_whitespace).for_each(|w| _ = u.values.entry(w).or_insert((i, k)));
                expr.into_iter().flat_map(words).for_each(|w| _ = u.code.entry(w).or_insert((i, k)));
            }
            if !r.deletes.contains(&ids[&x.name]) && !along.contains(&x.name) {
                x.name.match_indices('/').for_each(|(end, _)| _ = u.inside.entry(&x.name[..end]).or_insert(i));
            }
        }
        u
    }
}

/// Refuses to remove an operator that is not surely ours, that others use, or in which something of a person would be lost.
pub(super) fn authorize_removal(r: &Request, uses: &Uses, o: &Object, id: &str) -> Res<()> {
    let live = r.live;
    let full = format!("{}/{}", live.root, o.name);
    let deny = |m: String| Err(Diagnostic::error("E731", m).path(id));
    if o.owner.as_deref() != Some(owner_tag(&live.project).as_str()) {
        return deny(format!("ownership of {} is not confirmed", o.name));
    }
    match &o.consumers {
        None => return deny(format!("consumers of {} are unknown", o.name)),
        Some(c) if !c.is_empty() => return deny(format!("{} is still used by {}", o.name, c.join(", "))),
        _ => {}
    }
    if let Some(flags) = held_flags(o) {
        return deny(format!("somebody set the flag {flags} of {} by hand; take it off first, or remove the operator there", o.name));
    }
    if !readable(live, o) || !r.target.catalog.classes.contains_key(&o.class) {
        if o.opaque["children"].as_u64().is_some() {
            let m = match o.opaque["reopened"] == true {
                true => format!("{} cannot go with what is in it: {UNKNOWN}", o.name),
                false => format!("{} contains operators that the program did not make", o.name),
            };
            let fix = "delete them in TouchDesigner or move them out, then send again";
            return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
        }
        return deny(format!("{} holds data that this version cannot interpret", o.name));
    }
    let (name, own) = (o.name.as_str(), leaf(&o.name));
    // Conservative: any text that contains the name counts as a use.
    if let Some(i) = [name, &full].iter().filter_map(|w| uses.foreign.get(w)).min() {
        return deny(format!("{} is still used by the user operator {}", o.name, live.objects[*i].name));
    }
    // A wire that a person led to the top of one of ours, and that the program does not name.
    if let Some(x) = uses.under.get(name).map(|i| &live.objects[*i]) {
        let m = format!("{} cannot go: {} stands under it, by a wire that the program leaves to a person", o.name, x.name);
        let fix = format!("lead {} elsewhere in TouchDesigner, or give it `:under (ref ...)` in the program", x.name);
        return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
    }
    // The same for a parameter. The program would leave it alone, and it would lead nowhere.
    let named = [uses.values.get(name), uses.values.get(full.as_str()), uses.code.get(own)].into_iter().flatten().min();
    if let Some(at) = named.map(|(i, k)| format!("{}.{k}", live.objects[*i].name)) {
        let m = format!("{} is still used by {at}, a value that the program leaves to a person", o.name);
        let fix = format!("change {at} in TouchDesigner or set it in the program first");
        return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
    }
    match uses.inside.get(name).map(|i| &live.objects[*i]) {
        Some(x) => {
            let m = format!("{} still contains {}{}", o.name, x.name, why_it_stays(x));
            let fix = format!("the program did not make {}: delete it in TouchDesigner or move it out, then send again", x.name);
            Err(Diagnostic::error("E731", m).path(id).fix(fix, None))
        }
        None => Ok(()),
    }
}

/// Flags that a person set, if nothing else about the operator is unusual.
fn held_flags(o: &Object) -> Option<String> {
    let held: Vec<&str> = o.opaque["flags"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let only = o.opaque.as_object().is_some_and(|m| m.keys().all(|k| k == "flags" || k == "docked"));
    (only && !held.is_empty()).then(|| held.join(" and "))
}

/// Whether the host reported nothing about the operator that this version does not know, apart from what is docked at it.
fn readable(live: &Snapshot, o: &Object) -> bool {
    let docked = o.opaque["docked"].as_array().is_some_and(|d| d.len() == companions(live, o).len());
    o.opaque.is_null() || docked && o.opaque.as_object().is_some_and(|m| m.len() == 1)
}

/// Why an operator in a component does not go together with it. Empty for an operator that the host did not make.
fn why_it_stays(x: &Object) -> String {
    match (x.opaque["factory"].as_str(), &x.consumers) {
        (Some("changed"), _) => ", which TouchDesigner made and somebody changed".into(),
        (Some("unknown"), _) => format!(", and {UNKNOWN}; delete it by hand if it may go"),
        (Some(_), Some(c)) => format!(", which is used by {}", c.join(", ")),
        (Some(_), None) => ", whose users are unknown".into(),
        (None, _) => String::new(),
    }
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
}

/// Everything about an operator that may name another one.
fn texts(x: &Object) -> impl Iterator<Item = &str> {
    let params = x.params.values().flat_map(|v| ["value", "expr", "source"].into_iter().filter_map(|k| v[k].as_str()));
    x.inputs.iter().filter_map(|w| w["src"].as_str()).chain(params).chain(x.content.as_deref())
}
