//! Comparison of two catalogs.
use super::{Catalog, Class, without_texts};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// What only `y` has, and what only `x` has.
fn differ(x: BTreeSet<&String>, y: BTreeSet<&String>) -> (Vec<String>, Vec<String>) {
    (y.difference(&x).map(|s| s.to_string()).collect(), x.difference(&y).map(|s| s.to_string()).collect())
}

/// Machine-readable catalog comparison. Unknown and known defaults are different states.
pub fn diff(a: &Catalog, b: &Catalog) -> Value {
    let (added, removed) = differ(a.classes.keys().collect(), b.classes.keys().collect());
    let both = a.classes.iter().filter_map(|(name, x)| Some((name, x, b.classes.get(name)?)));
    let changed: Vec<Value> = both.flat_map(|(name, x, y)| class_changes(name, x, y)).collect();
    let types: Vec<Value> = a
        .types
        .keys()
        .chain(b.types.keys().filter(|k| !a.types.contains_key(*k)))
        .filter(|k| a.types.get(*k) != b.types.get(*k))
        .map(|k| json!({"type": k, "before": a.types.get(k), "after": b.types.get(k)}))
        .collect();
    let target_changed = a.target() != b.target();
    // Additions cannot invalidate an existing program. Everything else can, also under an unchanged version.
    let breaking = !removed.is_empty()
        || types.iter().any(|t| !t["before"].is_null())
        || changed.iter().any(|c| c["change"] != "added" && !(c["change"] == "members" && c["before"].is_null()));
    json!({
        "from": {"target": a.target(), "fingerprint": a.fingerprint()},
        "to": {"target": b.target(), "fingerprint": b.fingerprint()},
        "added_classes": added, "removed_classes": removed, "changes": changed, "type_changes": types,
        "target_changed": target_changed,
        "catalog_changed": a.fingerprint() != b.fingerprint(),
        "compatibility_review_required": target_changed || breaking,
        // Earlier name of the previous field.
        "migration_required": target_changed || breaking,
    })
}

fn class_changes(name: &str, x: &Class, y: &Class) -> Vec<Value> {
    let (more, fewer) = differ(x.params.keys().collect(), y.params.keys().collect());
    let mut changed = vec![];
    changed.extend(more.iter().map(|p| json!({"class": name, "param": p, "change": "added"})));
    changed.extend(fewer.iter().map(|p| json!({"class": name, "param": p, "change": "removed"})));
    if (&x.family, &x.parent) != (&y.family, &y.parent) {
        changed.push(json!({"class": name, "change": "lineage", "before": [x.family, x.parent], "after": [y.family, y.parent]}));
    }
    if x.observed != y.observed {
        changed.push(json!({"class": name, "change": "observed", "before": x.observed, "after": y.observed}));
    }
    for g in x.groups.keys().chain(y.groups.keys().filter(|g| !x.groups.contains_key(*g))) {
        let (u, v) = (x.groups.get(g), y.groups.get(g));
        if u != v {
            changed.push(json!({"class": name, "group": g, "change": "members", "before": u, "after": v}));
        }
    }
    for (p, u, v) in x.params.iter().filter_map(|(p, u)| Some((p, u, y.params.get(p)?))) {
        let facts = |p| {
            let mut v = serde_json::to_value(p).expect("param");
            without_texts(&mut v);
            v
        };
        let (u, v) = (facts(u), facts(v));
        let show = |x: Option<&Value>| x.cloned().unwrap_or_else(|| json!("unknown"));
        for f in ["type", "style", "menu", "default", "range", "unit", "group", "read_only", "dynamic"]
            .into_iter()
            .filter(|f| u.get(f) != v.get(f))
        {
            changed.push(json!({"class": name, "param": p, "change": f, "before": show(u.get(f)), "after": show(v.get(f))}));
        }
    }
    changed
}
