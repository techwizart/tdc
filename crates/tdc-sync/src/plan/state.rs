//! What operators keep: memory that a change may lose, and data behind a lock.
use super::{Operation, Plan, Request};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::Snapshot;
use tdc_ir::graph::{Driver, FLAG, Graph, Node, connector, container, is_state};
use tdc_schema::resolve::Memory;
use tdc_schema::schema::Target;

/// What a change of these fields does to the memory of an operator: `keep`, `unknown`, or nothing where it has none.
pub(super) fn impact(n: &Node, touched: &[String], t: &Target) -> Option<&'static str> {
    // An In or Out operator only passes on what it gets.
    let edge = n.id.ends_with("/@") || connector(t, &n.class).is_some();
    if touched.is_empty() || edge {
        return None;
    }
    let Some(c) = t.adapters.classes.get(&n.class) else {
        return (n.state_id.is_some() || !t.stateless(&n.class)).then_some("unknown");
    };
    if !c.stateful && n.state_id.is_none() {
        return None;
    }
    let safe = |k: &String| k == "name" || k.strip_prefix("par.").is_some_and(|f| c.state_safe_params.iter().any(|s| s == f));
    Some(if touched.iter().all(safe) { "keep" } else { "unknown" })
}

/// Whether these changes may give the image of an operator another size.
pub(super) fn resizes(n: &Node, touched: &[String], t: &Target) -> bool {
    let image = t.catalog.classes.get(&n.class).is_some_and(|c| c.family == "TOP");
    touched.iter().any(|k| k == "in.0" || image && k.starts_with("par."))
}

/// An operator that keeps an image loses it when what comes in gets another size, although nothing of itself changes. Borders of components
/// are left out, so that the real source counts.
pub(super) fn lost_images(p: &mut Plan, r: &Request, resized: &BTreeMap<&str, Vec<String>>) {
    let t = r.target;
    if !r.graph.nodes.iter().any(|n| t.memory(&n.class).is_some()) {
        return;
    }
    let real = r.graph.direct(t);
    for n in real.nodes.iter().filter(|n| r.live.by_id(&n.id).is_some()) {
        let Some(from) = t.memory(&n.class).and_then(|m| resized_source(&real, n, m, resized)) else { continue };
        p.state.insert(n.id.clone(), "unknown".into());
        p.approvals_required.insert(format!("state:{}", n.id));
        p.notes.push(format!(
            "{} gets another source, size or format, so {} may lose the image that it keeps, or keep the old size until it is reset",
            from.name, n.name
        ));
    }
}

/// The next operator before `n` from which another size or format may come. The search ends at an operator that decides alone about both.
fn resized_source<'g>(real: &'g Graph, n: &Node, m: &Memory, resized: &BTreeMap<&str, Vec<String>>) -> Option<&'g Node> {
    let mut at = n.inputs.get(m.input)?.as_ref();
    for _ in 0..64 {
        let from = real.node(&at?.src)?;
        let changed = |k: &str| resized.get(from.id.as_str()).is_some_and(|v| v.iter().any(|x| x == k));
        let set = |k: &String| match from.params.get(k) {
            Some(Driver::Constant { value }) => value.as_str().map(String::from),
            _ => None,
        };
        let alone = m.own.iter().all(|(k, v)| set(k).is_some_and(|x| v.contains(&x)))
            && m.follows.iter().all(|(k, v)| set(k).is_some_and(|x| !v.contains(&x)));
        if m.params.iter().any(|p| changed(&format!("par.{p}"))) || !alone && changed("in.0") {
            return Some(from);
        }
        if alone {
            return None;
        }
        at = from.inputs.first()?.as_ref();
    }
    None
}

/// A locked operator would not take what a plan writes. Where the program itself locked it, the plan opens it for the change and locks it again,
/// as a visible step. Data that a person froze is never replaced: the change is written behind the lock, and a note says so.
pub fn reopen(p: &mut Plan, author: &Graph, by_hand: impl Fn(&str, &str) -> bool, live: &Snapshot, t: &Target) {
    let Some(lock) = t.flags().iter().find(|f| f.name == "lock") else { return };
    let field = format!("{FLAG}{}", lock.attribute);
    let mut change = BTreeSet::new();
    for o in &p.operations {
        let id = o.id();
        let switch = matches!(o, Operation::SetParam { field, .. } if is_state(field));
        if !switch && !matches!(o, Operation::CreateNode { .. }) {
            change.insert(id.to_string());
        }
        change.extend(std::iter::successors(container(id), |c| container(c)).map(String::from));
    }
    let decided =
        |id: &str| p.operations.iter().any(|o| matches!(o, Operation::SetParam { id: i, field: f, .. } if i == id && *f == field));
    let (mut steps, mut notes) = (vec![], vec![]);
    for id in change.iter().filter(|id| !decided(id)) {
        let Some(o) = live.by_id(id).filter(|o| o.flags.get(&lock.attribute) == Some(&true)) else { continue };
        let ours = matches!(author.node(id).and_then(|n| n.params.get(&field)), Some(Driver::Constant { value }) if *value == true);
        if ours && !by_hand(id, &format!("par.{field}")) {
            steps.push(Operation::SetParam {
                id: id.clone(),
                expected_type: o.class.clone(),
                field: field.clone(),
                mode: "constant".into(),
                before: json!(true),
                after: json!(true),
                before_mode: None,
            });
        } else if !p.removed.contains(id) {
            notes.push(format!(
                "{} is locked by hand and keeps its data; what this plan changes there shows only after it is unlocked",
                o.name
            ));
        }
    }
    let at = p.operations.iter().take_while(|o| matches!(o, Operation::CreateNode { .. })).count();
    p.operations.splice(at..at, steps);
    p.notes.extend(notes);
}
