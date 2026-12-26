//! What may go: who uses an operator, what the host put next to it, and what therefore disappears with it or keeps it.
use super::{Plan, Request};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tdc_backend::snapshot::{Ids, Object, Snapshot, owner_tag};
use tdc_ir::graph::{Driver, Node, UNDER, folder_of};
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
    let own = name.rsplit('/').next().unwrap_or(name);
    let code = |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == own);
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

/// Refuses to remove an operator that is not surely ours, that others use, or in which something of a person would be lost.
pub(super) fn authorize_removal(r: &Request, ids: &Ids, o: &Object, id: &str, along: &BTreeSet<String>) -> Res<()> {
    let live = r.live;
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
            let m = format!("{} contains operators that the program did not make", o.name);
            let fix = "delete them in TouchDesigner or move them out, then send again";
            return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
        }
        return deny(format!("{} holds data that this version cannot interpret", o.name));
    }
    let foreign =
        |x: &Object| x.name != o.name && !along.contains(&x.name) && live.by_id(x.logical_id.as_deref().unwrap_or_default()).is_none();
    if let Some(x) = live.objects.iter().find(|x| foreign(x) && mentions(x, &o.name, &live.root)) {
        return deny(format!("{} is still used by the user operator {}", o.name, x.name));
    }
    // A wire that a person led to the top of one of ours, and that the program does not name.
    let hangs = |x: &&Object| {
        let ours = x.logical_id.as_deref().filter(|i| !r.deletes.contains(*i)).and_then(|i| r.graph.node(i));
        ours.is_some_and(|n| of_a_person(n, UNDER)) && x.params.get(UNDER).is_some_and(|v| v["value"] == o.name.as_str())
    };
    if let Some(x) = live.objects.iter().find(hangs) {
        let m = format!("{} cannot go: {} stands under it, by a wire that the program leaves to a person", o.name, x.name);
        let fix = format!("lead {} elsewhere in TouchDesigner, or give it `:under (ref ...)` in the program", x.name);
        return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
    }
    // The same for a parameter. The program would leave it alone, and it would lead nowhere.
    let named = live.objects.iter().filter(|x| x.name != o.name).find_map(|x| {
        let n = x.logical_id.as_deref().filter(|i| !r.deletes.contains(*i)).and_then(|i| r.graph.node(i))?;
        let (k, _) = x.params.iter().find(|(k, v)| of_a_person(n, k) && names(v, &o.name, &live.root))?;
        Some(format!("{}.{k}", x.name))
    });
    if let Some(at) = named {
        let m = format!("{} is still used by {at}, a value that the program leaves to a person", o.name);
        let fix = format!("change {at} in TouchDesigner or set it in the program first");
        return Err(Diagnostic::error("E731", m).path(id).fix(fix, None));
    }
    let inside = format!("{}/", o.name);
    let stays = |x: &&Object| x.name.starts_with(&inside) && !r.deletes.contains(&ids[&x.name]) && !along.contains(&x.name);
    match live.objects.iter().find(stays) {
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

/// Conservative: any text that contains the name counts as a use.
fn mentions(x: &Object, name: &str, root: &str) -> bool {
    let full = format!("{root}/{name}");
    let word = |s: &str| s == name || s == full || s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == name);
    let mut hit = x.inputs.iter().any(|w| w["src"].as_str().is_some_and(word));
    hit |= x.params.values().any(|v| ["value", "expr", "source"].iter().any(|k| v[*k].as_str().is_some_and(word)));
    hit | x.content.as_deref().is_some_and(word)
}
