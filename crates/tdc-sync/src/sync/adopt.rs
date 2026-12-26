//! Taking over operators that people made. It decides which of them the program describes; from there on the merge treats them like any other operator
//! whose confirmed state is what stands there now. So only what the program says in another way becomes a change.
use super::{Base, Known, Overrides};
use crate::plan::default_value;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Object, Snapshot, local};
use tdc_ir::graph::{CLONE, Driver, ENTER, EXTERNAL, Graph, LEAVE, Node, Wire, border, container, folder_of, is_component, is_root, leaf};
use tdc_schema::resolve::Contents;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

pub struct Adoption {
    /// The network as if everything that is taken over belonged to the program already.
    pub live: Snapshot,
    pub base: Base,
    /// Logical ids and names.
    pub taken: Vec<(String, String)>,
}

/// What makes an operator again, or comes and goes with another one, so that nobody can own it.
pub(crate) fn made_by(o: &Object, live: &Snapshot) -> Option<String> {
    if let Some(r) = o.opaque["replicator"].as_str() {
        return Some(format!("{r} made it and makes it again; take over the Replicator and its master instead"));
    }
    let docks = |x: &&Object| {
        let own = |d: &Value| d.as_str() == Some(leaf(&o.name));
        folder_of(&x.name) == folder_of(&o.name) && x.opaque["docked"].as_array().is_some_and(|d| d.iter().any(own))
    };
    live.objects.iter().find(docks).map(|x| format!("TouchDesigner docked it at {}, with which it comes and goes", x.name))
}

/// Whether what is in a component of a person can become a part of the program. A clone, a component from a file or a private one has contents
/// that others decide about; it can only be taken over as one operator.
pub(crate) fn openable(o: &Object, live: &Snapshot, t: &Target) -> bool {
    let filled =
        |k: &str| o.params.get(k).is_some_and(|v| v["mode"] != "constant" || v["value"].as_str().is_some_and(|x| !x.trim().is_empty()));
    let component = t.catalog.classes.get(&o.class).is_some_and(|c| c.family == "COMP");
    component
        && o.opaque["children"].as_u64().is_some_and(|n| n > 0)
        && live.by_logical(o).is_none()
        && o.opaque["private"] != true
        && made_by(o, live).is_none()
        && t.contents(&o.class).is_none_or(|k| k.contents != Contents::Own)
        && !filled(CLONE)
        && !o.params.keys().any(|k| t.loads(&o.class, k) && filled(k))
}

/// The In and Out operators of people that do what those at the borders of the program do: the same class at the same connector, for the same
/// source. `known` are the names of the other operators by id.
pub(crate) fn borders(g: &Graph, live: &Snapshot, known: &BTreeMap<String, String>, t: &Target) -> Vec<(String, String)> {
    let (mut at, mut out) = (known.clone(), vec![]);
    let order = |class: &str| t.adapters.lowering.values().find(|r| r.class == class).and_then(|r| r.operands.get("order"));
    let place = |v: Option<f64>| v.unwrap_or(0.0);
    let mut homes: Vec<&Node> = g.nodes.iter().filter(|n| is_component(&n.id) && !is_root(&n.id)).collect();
    homes.sort_by_key(|n| n.id.matches("/@").count());
    for home in homes {
        let Some(h) = at.get(&home.id).and_then(|n| live.object(n)) else { continue };
        for side in [ENTER, LEAVE] {
            let number = |n: &Node| match order(&n.class).and_then(|k| n.params.get(k)) {
                Some(Driver::Constant { value }) => place(value.as_f64()),
                _ => 0.0,
            };
            let mut made: Vec<&Node> = g.nodes.iter().filter(|n| border(&n.id) == Some((home.id.as_str(), side))).collect();
            made.sort_by(|a, b| number(a).total_cmp(&number(b)));
            let classes: BTreeSet<&str> = sides(t, side);
            let seat = |o: &Object| place(order(&o.class).and_then(|k| o.params.get(k)).and_then(|v| v["value"].as_f64()));
            let mut there: Vec<&Object> =
                live.objects.iter().filter(|o| folder_of(&o.name) == h.name && classes.contains(o.class.as_str())).collect();
            there.sort_by(|a, b| seat(a).total_cmp(&seat(b)).then_with(|| a.name.cmp(&b.name)));
            for (j, n) in made.into_iter().enumerate() {
                let wire = if side == ENTER { home.inputs.get(j) } else { n.inputs.first() }.and_then(Option::as_ref);
                let from =
                    wire.and_then(|w| Some((w.src.strip_prefix(EXTERNAL).map(String::from).or_else(|| at.get(&w.src).cloned())?, w.out)));
                let source = |k: usize, o: &Object| {
                    let w = Wire::read(if side == ENTER { h.inputs.get(k) } else { o.inputs.first() }?)?;
                    Some((local(&w.src, &live.root).to_string(), w.out))
                };
                let used = |o: &Object| at.values().any(|x| *x == o.name);
                let one = there.iter().enumerate().find(|(k, o)| from.is_some() && o.class == n.class && !used(o) && source(*k, o) == from);
                if let Some((_, o)) = one {
                    at.insert(n.id.clone(), o.name.clone());
                    out.push((n.id.clone(), o.name.clone()));
                }
            }
        }
    }
    out
}

/// Classes of the operators at one side of a component.
fn sides<'t>(t: &'t Target, side: &str) -> BTreeSet<&'t str> {
    let word = if side == ENTER { "enter " } else { "leave " };
    t.adapters.lowering.iter().filter(|x| x.0.starts_with(word)).map(|x| x.1.class.as_str()).collect()
}

/// Finds the operators in `live.adopting` that the program describes, by identity or by name.
pub fn adopt(author: &Graph, base: Option<&Base>, live: &Snapshot, initial: &Overrides, t: &Target) -> Res<Adoption> {
    if live.synthetic_identity || !live.complete {
        return Err(Diagnostic::error("E702", "only operators of a running host can be taken over, in a complete snapshot"));
    }
    let ours = |id: &str| base.is_some_and(|b| b.objects.contains_key(id)) && live.by_id(id).is_some();
    let named = |n: &Node| live.object(&n.name).filter(|o| live.by_logical(o).is_none());
    let mut taken: Vec<(String, String)> = vec![];
    for n in author.nodes.iter().filter(|n| !is_root(&n.id) && border(&n.id).is_none() && !ours(&n.id)) {
        let Some(o) = live.by_id(&n.id).or_else(|| named(n)).filter(|o| live.covers(&o.name) && o.class == n.class) else { continue };
        if made_by(o, live).is_none() {
            taken.push((n.id.clone(), o.name.clone()));
        }
    }
    for w in live.adopting.iter().filter(|w| *w != "*") {
        if !taken.iter().any(|(_, n)| n == w || n.starts_with(&format!("{w}/"))) {
            return Err(refusal(w, author, live, &ours));
        }
    }
    let mut known: BTreeMap<String, String> = taken.iter().cloned().collect();
    known.extend(author.nodes.iter().filter(|n| ours(&n.id)).filter_map(|n| Some((n.id.clone(), live.by_id(&n.id)?.name.clone()))));
    taken.extend(borders(author, live, &known, t).into_iter().filter(|(id, n)| live.covers(n) && !ours(id)));
    let mut b = base.cloned().unwrap_or_else(|| {
        let none = Graph {
            nodes: vec![],
            outputs: vec![],
            generated: BTreeSet::new(),
            edges: BTreeSet::new(),
            ordered: BTreeSet::new(),
            ..author.clone()
        };
        Base::confirm(&none, initial, &live.claim(&[]), t)
    });
    let claimed = live.claim(&taken);
    let ids = claimed.ids();
    for (id, name) in &taken {
        let o = claimed.object(name).expect("found there");
        let mut seen = claimed.fields(o, &ids, t);
        seen.insert("defaults_observed".into(), json!(o.defaults_observed));
        // Manual values of an operator that stood here before say nothing about this one.
        if b.objects.contains_key(id) {
            b.overrides.fields.remove(id);
        }
        b.overrides.tombstones.remove(id);
        // What a person calls it stays, also where the program would find another name.
        if author.node(id).is_some_and(|n| leaf(&n.name) != leaf(name)) {
            b.overrides.set(id, "name", json!(name), false);
        }
        // The program says all of this for the first time. Only its names are known from before, so that another one there counts as given by hand.
        if let Some(n) = author.node(id) {
            let seat = border(id).and_then(|_| n.params.iter().next()).map(|(k, _)| {
                let v = o.params.get(k).map_or(json!(0.0), |v| v["value"].clone());
                (k.clone(), Driver::Constant { value: v })
            });
            // At rest it is the first connector. The program would write the same down as a value.
            if let Some((k, _)) = seat.as_ref().filter(|(k, _)| !o.params.contains_key(k)) {
                b.overrides.set(id, &format!("par.{k}"), default_value(), false);
            }
            let node = Node { params: seat.into_iter().collect(), inputs: vec![], content: None, ..n.clone() };
            b.author.nodes.retain(|x| x.id != *id);
            b.author.nodes.push(node);
        }
        b.confirmed.insert(id.clone(), seen);
        let known =
            Known { name: name.clone(), class: o.class.clone(), handle: o.handle.clone(), flags: o.flags.clone(), looks: o.looks.clone() };
        b.objects.insert(id.clone(), known);
    }
    Ok(Adoption { live: claimed, base: b, taken })
}

/// Why an operator that somebody named cannot be taken over.
fn refusal(name: &str, author: &Graph, live: &Snapshot, ours: &dyn Fn(&str) -> bool) -> Box<Diagnostic> {
    let deny = |m: String| Diagnostic::error("E731", format!("{name} cannot be taken over: {m}"));
    let Some(o) = live.object(name) else { return deny("there is no such operator in this component".into()) };
    if let Some(id) = live.by_logical(o).filter(|id| ours(id)) {
        return deny(format!("the program manages it already, as {id}"));
    }
    if let Some(why) = made_by(o, live) {
        return deny(why);
    }
    match author.nodes.iter().find(|n| n.name == name) {
        Some(n) if n.class != o.class => deny(format!("it is a {}, and the program describes a {} with this name", o.class, n.class)),
        _ => deny("the program does not describe it".into()).fix(
            format!("`tdl snapshot --adopt {name} --out live.json` and `tdl import live.json --out imported` write it as source; bring that into the program first"),
            None,
        ),
    }
}

/// The highest of the operators that a plan takes over. A yes to a component covers what is in it.
pub fn roots(taken: &[(String, String)]) -> Vec<&(String, String)> {
    let within = |id: &str| std::iter::successors(container(id), |c| container(c)).any(|c| taken.iter().any(|x| x.0 == c));
    taken.iter().filter(|x| !within(&x.0)).collect()
}
