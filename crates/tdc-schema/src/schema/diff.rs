//! Comparison of two catalogs.
use super::{Catalog, Class, Param};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What differs about a class or a parameter that both catalogs have, or which side has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Added,
    Removed,
    /// Family or parent of a class.
    Lineage,
    /// How many inputs a class has.
    Inputs,
    /// What else a running TouchDesigner told about a class.
    Observed,
    /// Parameters of a group.
    Members,
    Type,
    Page,
    Style,
    HelpStyle,
    Menu,
    Default,
    Range,
    Group,
    ReadOnly,
    /// Whether TouchDesigner shows a parameter, and everything about one that it does not show and no program can set.
    Hidden,
    Dynamic,
    Filtered,
}

impl What {
    /// Fields of a parameter that are compared, with their names in a catalog. Those that a fingerprint covers have to be among them.
    const FIELDS: [(What, &str); 12] = [
        (What::Type, "type"),
        (What::Page, "page"),
        (What::Style, "style"),
        (What::HelpStyle, "help_style"),
        (What::Menu, "menu"),
        (What::Default, "default"),
        (What::Range, "range"),
        (What::Group, "group"),
        (What::ReadOnly, "read_only"),
        (What::Hidden, "hidden"),
        (What::Dynamic, "dynamic"),
        (What::Filtered, "filtered"),
    ];
}

/// One change of a class, or of the parameter or group of it that is named.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub class: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(rename = "change")]
    pub what: What,
    /// The fact itself, with null for a group or an answer that is not there. Absent where a parameter came or went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

impl Change {
    fn of(class: &str, what: What) -> Change {
        Change { class: class.into(), param: None, group: None, what, before: None, after: None }
    }

    fn sides(self, before: Value, after: Value) -> Change {
        Change { before: Some(before), after: Some(after), ..self }
    }

    /// Additions cannot invalidate an existing program, and neither can what only says how something is known. Everything else can.
    fn breaks(&self) -> bool {
        match self.what {
            What::Added | What::Style | What::HelpStyle | What::Hidden | What::Dynamic | What::Filtered => false,
            What::Members => self.before != Some(Value::Null),
            // How many parameters were counted or added says nothing by itself. Those that count are changes of their own.
            What::Observed => {
                let of = |v: &Option<Value>| {
                    ["outputs", "content", "hangs", "refused"].map(|f| v.as_ref().map_or(Value::Null, |v| v[f].clone()))
                };
                of(&self.before) != of(&self.after)
            }
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TypeChange {
    #[serde(rename = "type")]
    pub ty: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Side {
    pub target: String,
    pub fingerprint: String,
}

/// Everything that differs between two catalogs. Unknown and known defaults are different states.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Differences {
    pub from: Side,
    pub to: Side,
    pub added_classes: Vec<String>,
    pub removed_classes: Vec<String>,
    pub changes: Vec<Change>,
    pub type_changes: Vec<TypeChange>,
    pub target_changed: bool,
    /// Whether a project has to be locked again.
    pub catalog_changed: bool,
    pub compatibility_review_required: bool,
}

impl Differences {
    pub fn between(a: &Catalog, b: &Catalog) -> Differences {
        let (added_classes, removed_classes) = differ(a.classes.keys().collect(), b.classes.keys().collect());
        let both = a.classes.iter().filter_map(|(name, x)| Some((name, x, b.classes.get(name)?)));
        let changes: Vec<Change> = both.flat_map(|(name, x, y)| class_changes(name, x, y)).collect();
        let type_changes: Vec<TypeChange> = a
            .types
            .keys()
            .chain(b.types.keys().filter(|k| !a.types.contains_key(*k)))
            .filter(|k| a.types.get(*k) != b.types.get(*k))
            .map(|k| TypeChange { ty: k.clone(), before: a.types.get(k).cloned(), after: b.types.get(k).cloned() })
            .collect();
        let side = |c: &Catalog| Side { target: c.target(), fingerprint: c.fingerprint() };
        let (from, to) = (side(a), side(b));
        let target_changed = from.target != to.target;
        // Also under an unchanged version.
        let breaking = !removed_classes.is_empty() || type_changes.iter().any(|t| t.before.is_some()) || changes.iter().any(Change::breaks);
        Differences {
            target_changed,
            catalog_changed: from.fingerprint != to.fingerprint,
            compatibility_review_required: target_changed || breaking,
            from,
            to,
            added_classes,
            removed_classes,
            changes,
            type_changes,
        }
    }

    /// How many changes there are of each kind.
    pub fn counts(&self) -> BTreeMap<What, usize> {
        let mut out = BTreeMap::new();
        self.changes.iter().for_each(|c| *out.entry(c.what).or_default() += 1);
        out
    }
}

/// What only `y` has, and what only `x` has.
fn differ(x: BTreeSet<&String>, y: BTreeSet<&String>) -> (Vec<String>, Vec<String>) {
    (y.difference(&x).map(|s| s.to_string()).collect(), x.difference(&y).map(|s| s.to_string()).collect())
}

fn class_changes(name: &str, x: &Class, y: &Class) -> Vec<Change> {
    let (more, fewer) = differ(x.params.keys().collect(), y.params.keys().collect());
    let of = |param: &str, what| Change { param: Some(param.into()), ..Change::of(name, what) };
    let mut changed: Vec<Change> = more.iter().map(|p| of(p, What::Added)).chain(fewer.iter().map(|p| of(p, What::Removed))).collect();
    if (&x.family, &x.parent) != (&y.family, &y.parent) {
        changed.push(Change::of(name, What::Lineage).sides(json!([x.family, x.parent]), json!([y.family, y.parent])));
    }
    if x.inputs != y.inputs {
        changed.push(Change::of(name, What::Inputs).sides(json!(x.inputs), json!(y.inputs)));
    }
    if x.observed != y.observed {
        changed.push(Change::of(name, What::Observed).sides(json!(x.observed), json!(y.observed)));
    }
    for g in x.groups.keys().chain(y.groups.keys().filter(|g| !x.groups.contains_key(*g))) {
        let (u, v) = (x.groups.get(g), y.groups.get(g));
        if u != v {
            changed.push(Change { group: Some(g.clone()), ..Change::of(name, What::Members) }.sides(json!(u), json!(v)));
        }
    }
    for p in x.hidden.keys().chain(y.hidden.keys().filter(|p| !BTreeMap::contains_key(&x.hidden, *p))) {
        let (u, v) = (x.hidden.get(p), y.hidden.get(p));
        if u != v {
            changed.push(of(p, What::Hidden).sides(json!(u), json!(v)));
        }
    }
    for (p, u, v) in x.params.iter().filter_map(|(p, u)| Some((p, u, y.params.get(p)?))) {
        let fields = |p: &Param| {
            let mut v = json!(p);
            v.get_mut("menu").and_then(Value::as_object_mut).map(|m| m.remove("labels"));
            v
        };
        let (u, v) = (fields(u), fields(v));
        let show = |x: Option<&Value>| x.cloned().unwrap_or_else(|| json!("unknown"));
        let other = What::FIELDS.into_iter().filter(|(_, f)| u.get(f) != v.get(f));
        changed.extend(other.map(|(what, f)| of(p, what).sides(show(u.get(f)), show(v.get(f)))));
    }
    changed
}
