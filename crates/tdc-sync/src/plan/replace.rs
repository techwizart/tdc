//! Another version of a component from a file: what a person would lose, and what carries over.
use super::Plan;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_backend::snapshot::Object;
use tdc_ir::graph::{Fields, Node, TOX};
use tdc_schema::custom::{Told, Tox};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// Files of an operator before and after, if the component is to come from another file now.
pub(super) fn upgrade(o: &Object, want: Option<&Value>) -> Option<(String, String)> {
    let read = |v: &Value| Tox::read(v["value"].as_str()?);
    let (old, new) = (read(o.params.get(TOX)?)?, read(want?)?);
    (old.1 != new.1).then_some((old.0, new.0))
}

/// What another version of a component from a file means: which parameters come, go or change their kind, and what a person would lose.
/// The bridge finds the same again before it replaces anything.
pub(super) fn replace(p: &mut Plan, o: &Object, n: &Node, t: &Target, files: &(String, String), want: &Fields) -> Res<()> {
    let deny = |m: String| Err(Diagnostic::error("E731", m).path(&n.id));
    if let Some(k) = o.opaque.as_object().and_then(|m| m.keys().find(|k| *k != "flags")) {
        return deny(format!("{} cannot be replaced by the new {}: it has `{k}`, which a new component would not have", o.name, files.1));
    }
    let new = &t.tox(&n.class).expect("a graph with this field was checked").interface.params;
    let interface = interface_change(&o.interface, new);
    p.notes.push(format!(
        "{} is replaced by another version of {}. {interface}. Values of its parameters that you set stay. Everything inside is made new: what somebody changed there, \
         what it remembers and what is in its storage is lost{}",
        o.name,
        files.1,
        if o.inside_changed { ", and so are the operators that somebody added inside" } else { "" }
    ));
    p.preconditions.get_mut(&n.id).expect("every operator that stays has one").inside = o.inside.clone();
    for (k, x) in &o.interface {
        let used = x["used"].as_array().is_some_and(|u| !u.is_empty());
        let by_hand = x["moved"] == json!(true) && !want.contains_key(&format!("par.{k}"));
        if !used && !by_hand {
            continue;
        }
        let what = match carries(&if by_hand { x.clone() } else { undriven(x) }, new.get(k)) {
            "gone" => "delete",
            "no" => "reset",
            _ => {
                let mode = x["driver"]["mode"].as_str().unwrap_or("constant");
                if by_hand && !["constant", "expression", "bind"].contains(&mode) {
                    return deny(format!(
                        "{}.{k} is driven by a channel export, which cannot be carried over; remove the export first",
                        o.name
                    ));
                }
                continue;
            }
        };
        p.approvals_required.insert(format!("{what}:{}#{k}", n.id));
        if used {
            let by: Vec<&str> = x["used"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            p.notes.push(format!("{}.{k} is read by {}", o.name, by.join(", ")));
        }
    }
    p.state.insert(n.id.clone(), "reset".into());
    p.approvals_required.insert(format!("state:{}", n.id));
    Ok(())
}

/// Which parameters of a component come, go or change their kind.
fn interface_change(old: &BTreeMap<String, Value>, new: &BTreeMap<String, Told>) -> String {
    let mut parts = vec![];
    let mut part = |what: &str, names: Vec<&str>| {
        if !names.is_empty() {
            parts.push(format!("{what}: {}", names.join(", ")));
        }
    };
    part("new parameters", new.keys().filter(|k| !old.contains_key(*k)).map(String::as_str).collect());
    part("parameters that go", old.keys().filter(|k| !new.contains_key(*k)).map(String::as_str).collect());
    let other = |(k, x): &(&String, &Value)| carries(&undriven(x), new.get(*k)) == "no";
    part("parameters of another kind", old.iter().filter(other).map(|(k, _)| k.as_str()).collect());
    if parts.is_empty() { "its parameters stay".to_string() } else { parts.join("; ") }
}

/// A parameter without its driver, so that only its kind counts.
fn undriven(x: &Value) -> Value {
    let mut x = x.clone();
    x["driver"] = Value::Null;
    x
}

/// Whether a parameter of a component goes over to another version of its file: `yes`, `no` or `gone`. The same table as `carries` in the bridge.
/// `have` holds type, style and driver; without a driver only the kind counts.
pub fn carries(have: &Value, to: Option<&Told>) -> &'static str {
    const TEXTS: &[&str] = &["ParStr", "ParFile", "ParFileSave", "ParFolder", "ParStrMenu"];
    let Some(to) = to else { return "gone" };
    let (a, b) = (have["type"].as_str().unwrap_or_default(), to.ty.as_str());
    let style = have["style"].as_str().unwrap_or_default();
    let good = |x: bool| if x { "yes" } else { "no" };
    if a != b && (a, b) != ("ParInt", "ParFloat") && !(TEXTS.contains(&a) && TEXTS.contains(&b)) {
        return "no";
    }
    let family = |s: &str| s.replace("Multi", "");
    if b == "ParOP" && family(&to.style) != "OP" && family(&to.style) != family(style) {
        return "no";
    }
    let d = &have["driver"];
    if d["mode"] != "constant" {
        return "yes";
    }
    let v = &d["value"];
    match b {
        "ParMenu" => good(v.as_str().is_some_and(|v| to.menu.iter().flatten().any(|m| m == v))),
        "ParInt" | "ParFloat" => {
            let edge = |i: usize| to.range.as_ref().and_then(|r| r[i].as_f64());
            let x = v.as_f64().unwrap_or_default();
            good(edge(0).is_none_or(|e| x >= e) && edge(1).is_none_or(|e| x <= e))
        }
        "ParOP" if style.ends_with("Multi") && !to.style.ends_with("Multi") => {
            good(v.as_str().unwrap_or_default().split_whitespace().count() < 2)
        }
        _ => "yes",
    }
}
