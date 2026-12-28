//! Whether a catalog has everything that its sources say. It shares no code with the merge on purpose: a mistake there must not hide itself here.
use super::{Answers, WHOLE, view_state};
use crate::custom::{Learned, Told};
use crate::schema::{Catalog, Cause, Class, Outcome, ParKind, Param, Property};
use serde_json::Value;
use std::collections::BTreeMap;

/// Whether a list of facts that are no facts about the class names this one.
fn named(all: &[String], fact: &str) -> bool {
    all.iter().any(|x| x == fact || x == WHOLE)
}

/// The catalog says that TouchDesigner has something else there.
fn disputed(p: &Param, of: Property) -> bool {
    p.conflicts.iter().any(|c| matches!(c.cause, Cause::Told(x, _) if x == of))
}

/// Numbers count and not how they are written. Whole numbers are the same only to the last digit. A parameter that takes fractions may hold them in `single` precision.
fn same(a: &Value, b: &Value, single: bool) -> bool {
    let fraction = |a: f64, b: f64| a == b || single && a as f32 == b as f32;
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b, single)),
        (Value::Bool(x), n) | (n, Value::Bool(x)) if n.is_number() => n.as_f64() == Some(f64::from(u8::from(*x))),
        _ => a == b || (single || a.is_f64() || b.is_f64()) && a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| fraction(a, b)),
    }
}

/// What a declaration says about a parameter and the catalog does not.
fn declared(c: &Catalog, x: &Param, y: &Param) -> Vec<String> {
    let mut out = vec![];
    let mut lost = |bad: bool, what: String| out.extend(bad.then_some(what));
    lost(x.ty != y.ty && c.kind(x) != ParKind::Unknown, format!("the type {}", x.ty));
    lost((&x.page, &x.style, &x.help_style) != (&y.page, &y.style, &y.help_style), "the page or the style".into());
    lost(x.conflicts.iter().any(|d| !y.conflicts.contains(d)), "a difference between its sources".into());
    for v in x.menu.iter().filter(|m| !m.is_borrowed()).flat_map(|m| &m.values) {
        let told = || y.conflicts.iter().any(|d| matches!(d.cause, Cause::Told(Property::Menu, _)) && d.text.contains(&format!("{v:?}")));
        lost(!y.menu.as_ref().is_some_and(|m| m.values.contains(v)) && !told(), format!("the menu item {v:?}"));
    }
    for (of, old, new) in [(Property::Default, &x.default, &y.default), (Property::Range, &x.range, &y.range)] {
        let Some(old) = old else { continue };
        lost(
            !new.as_ref().is_some_and(|n| same(&n.value, &old.value, c.kind(y) == ParKind::Float) || disputed(y, of)),
            format!("the {} {}", of.word(), old.value),
        );
    }
    out
}

/// What an answer says about a parameter and the catalog does not.
fn told(c: &Catalog, x: &Told, y: &Param) -> Vec<String> {
    // Then nobody knows which of both the rest of the answer fits.
    if y.conflicts.iter().any(|d| d.cause == Cause::Told(Property::Type, Outcome::Contradicted)) {
        return vec![];
    }
    let mut out = vec![];
    let mut lost = |bad: bool, what: String| out.extend(bad.then_some(what));
    for (all, list, what) in [(&x.varies, &y.dynamic, "varies"), (&x.filtered, &y.filtered, "was left out")] {
        all.iter().filter(|f| !named(list, f)).for_each(|f| lost(true, format!("that its {f} {what}")));
    }
    if named(&x.varies, WHOLE) {
        return out;
    }
    let kind = c.kind(y);
    lost(kind == ParKind::Unknown && c.types.contains_key(&x.ty), format!("the type {}", x.ty));
    lost(!x.label.is_empty() && y.label.as_ref() != Some(&x.label), format!("the label {:?}", x.label));
    lost((x.read_only, x.hidden) != (y.read_only, y.hidden), "whether it is read-only or hidden".into());
    let has = |f: &Option<crate::schema::Fact<Value>>, v: &Value| {
        f.as_ref().is_some_and(|f| f.evidence.certain() && same(&f.value, v, kind == ParKind::Float))
    };
    // An event keeps no value.
    lost(!x.default.is_null() && kind != ParKind::Pulse && !has(&y.default, &x.default), format!("the default {}", x.default));
    if let Some(r) = x.range.as_ref().filter(|_| matches!(kind, ParKind::Float | ParKind::Int)) {
        lost(!has(&y.range, &Value::from(r.to_vec())), format!("the range {r:?}"));
    }
    lost(x.numbers.is_some() && y.menu.as_ref().and_then(|m| m.numbers) != x.numbers, "the numbers of its menu".into());
    for (i, v) in x.menu.iter().flatten().enumerate() {
        let menu = y.menu.as_ref().filter(|m| m.values.contains(v));
        lost(menu.is_none(), format!("the menu item {v:?}"));
        let label = x.menu_labels.as_ref().and_then(|l| l.get(i)).filter(|l| !l.is_empty() && *l != v);
        lost(
            menu.zip(label).is_some_and(|(m, l)| !m.labels.get(v).is_some_and(|all| all.contains(l.as_str()))),
            format!("the label of {v:?}"),
        );
    }
    out
}

/// What an answer says about an operator itself and the catalog does not.
fn operator(x: &Learned, k: &Class) -> Vec<String> {
    let mut out = vec![];
    let mut lost = |bad: bool, what: &str| out.extend(bad.then(|| what.to_string()));
    let steady = |f: &str| !named(&x.varies, f);
    let Some(o) = &k.observed else { return vec!["the whole answer".into()] };
    // What stands in a component decides about its connectors.
    if k.family != "COMP" {
        let inputs = k.inputs.as_ref().is_some_and(|f| f.evidence.certain() && f.value == [x.min_inputs, x.max_inputs]);
        lost(!inputs && steady("min_inputs") && steady("max_inputs"), "the number of inputs");
        lost(o.outputs != Some(x.outputs) && steady("outputs"), "the number of outputs");
    }
    lost(o.content != x.text && steady("text"), "whether it has a text");
    lost(o.refused != x.refused, "whether a new one can be made");
    lost(o.hangs != x.hangs && steady("hangs"), "its connectors at the top and the bottom");
    for (g, all) in x.groups.iter().filter(|_| steady("groups")) {
        let shown = all.iter().all(|m| BTreeMap::contains_key(&k.params, m));
        let line = k.groups.values().any(|x| x.len() == all.len() && all.iter().all(|m| x.contains(m)));
        let said = || all.iter().any(|m| k.params.get(m).is_some_and(|p| disputed(p, Property::Group)));
        let hidden = || all.iter().filter(|m| *m != g).filter_map(|m| k.hidden.get(m)).any(|p| p.group.as_ref() != Some(g));
        lost(shown && !line && !said() || hidden(), &format!("the group {g}"));
    }
    out
}

impl Answers {
    /// Every fact of the declarations and of these answers that the catalog `made` from them lacks, and of which it does not say why. What it does say: a value that TouchDesigner
    /// replaced stands in a `Discrepancy`, what differs between operators in `dynamic`, and what may be private in `filtered`. A type that nobody knows makes a parameter
    /// uncountable (`left_out`), and a later block of a numbered list is declared like the first one.
    pub fn unexplained(&self, before: &Catalog, made: &Catalog) -> Vec<String> {
        let mut out = vec![];
        for (n, old) in &before.classes {
            let Some(k) = made.classes.get(n) else {
                out.push(format!("{n}: the operator"));
                continue;
            };
            for (p, x) in &old.params {
                match BTreeMap::get(&k.params, p) {
                    Some(y) => out.extend(declared(made, x, y).into_iter().map(|what| format!("{n}.{p}: {what}"))),
                    None => out.push(format!("{n}.{p}: the parameter")),
                }
            }
            for (g, all) in old.groups.iter().filter(|(g, all)| k.groups.get(*g) != Some(all)) {
                let shown = k.groups.values().any(|x| x.len() == all.len() && all.iter().all(|m| x.contains(m)));
                let line = format!("declared is {g}: ");
                let said = || k.params.values().flat_map(|p| &p.conflicts).any(|d| d.text.contains(&line));
                out.extend((!shown && !said()).then(|| format!("{n}: the group {g}")));
            }
        }
        for (n, x) in &self.classes {
            let Some(k) = made.classes.get(n) else {
                out.push(format!("{n}: the whole answer"));
                continue;
            };
            out.extend(operator(x, k).into_iter().map(|what| format!("{n}: {what}")));
            let mut uncounted = 0;
            for (p, x) in &x.params {
                match BTreeMap::get(&k.params, p).or_else(|| BTreeMap::get(&k.hidden, p)) {
                    Some(y) => out.extend(told(made, x, y).into_iter().map(|what| format!("{n}.{p}: {what}"))),
                    None if k.params.block(p).is_some() || k.hidden.block(p).is_some() || view_state(x) => {}
                    None if named(&x.varies, WHOLE) || !made.types.contains_key(&x.ty) => uncounted += 1,
                    None => out.push(format!("{n}.{p}: the parameter")),
                }
            }
            let left = k.observed.as_ref().map_or(0, |o| o.left_out);
            out.extend((left != uncounted).then(|| format!("{n}: {uncounted} parameters are left out, and the catalog says {left}")));
        }
        for (n, value) in &self.counted {
            let known = |k: &Class| {
                k.family == "COMP"
                    || k.inputs.as_ref().is_some_and(|f| f.evidence.certain() && (f.value == *value || self.classes.contains_key(n)))
            };
            out.extend((!made.classes.get(n).is_some_and(known)).then(|| format!("{n}: the number of inputs")));
        }
        out
    }
}
