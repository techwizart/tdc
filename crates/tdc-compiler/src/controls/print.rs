//! Prints a table of controls as the brackets of a component. The inverse of `bind` and `describe`.
use super::{KINDS, header_name, host_name, label_of, parts};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tdc_schema::controls::in_block;
use tdc_syntax::syntax::quote;
use tdc_types::scalar::Lit;

type Row = Map<String, Value>;

/// How the body of a component names one parameter of its controls, and the kind of the control.
pub struct Named {
    pub form: String,
    pub kind: String,
}

/// The inverse of `bind` and `describe`: the brackets that make these controls, or `None` if no program can. `taken` are names that would hide
/// others in the body.
pub fn print(text: &str, taken: &dyn Fn(&str) -> bool) -> Option<String> {
    written(text, taken).map(|x| x.0)
}

/// What the body calls the controls that `print` writes, by the names of their parameters.
pub fn names(text: &str, taken: &dyn Fn(&str) -> bool) -> BTreeMap<String, Named> {
    written(text, taken).map(|x| x.1).unwrap_or_default()
}

fn written(text: &str, taken: &dyn Fn(&str) -> bool) -> Option<(String, BTreeMap<String, Named>)> {
    let mut named = BTreeMap::new();
    let rows: Vec<Value> = serde_json::from_str(text).ok()?;
    let mut out: Vec<String> = vec![];
    // Names in the program of the controls that `:enable` can use.
    let mut switches: BTreeMap<String, String> = BTreeMap::new();
    let mut binders: Vec<String> = vec![];
    let mut page: Option<&str> = None;
    for r in &rows {
        let o = r.as_object()?;
        let (name, label, kind) = (o.get("name")?.as_str()?, o.get("label")?.as_str()?, o.get("kind")?.as_str()?);
        let on = o.get("page").and_then(Value::as_str);
        if on != page {
            out.push(format!(":page {}", quote(on?)));
            page = on;
        }
        if kind == "header" {
            if name != header_name(label) || label.trim().is_empty() {
                return None;
            }
            out.push(format!(":header {}", quote(label)));
            continue;
        }
        let c = control(o, false, &|n| taken(n) || binders.iter().any(|b| b == n), &switches)?;
        binders.push(c.binder.clone());
        if matches!(kind, "toggle" | "momentary") {
            switches.insert(name.into(), c.binder.clone());
        }
        out.push(format!("{} {}", c.binder, c.form));
        named.extend(c.named);
    }
    (!rows.is_empty()).then(|| (format!("[{}]", out.join(" ")), named))
}

/// One control as the program writes it.
struct Written {
    binder: String,
    form: String,
    /// What the body calls its parameters.
    named: Vec<(String, Named)>,
}

fn control(o: &Row, in_block: bool, taken: &dyn Fn(&str) -> bool, switches: &BTreeMap<String, String>) -> Option<Written> {
    let (name, label, kind) = (o.get("name")?.as_str()?, o.get("label")?.as_str()?, o.get("kind")?.as_str()?);
    let binder = binder_of(name, label, in_block, taken)?;
    let head = KINDS.iter().find(|k| k.1 == if kind == "int" { "float" } else { kind })?.0;
    let (values, used, named) = if kind == "sequence" {
        let (values, named) = blocks(o, name, &binder)?;
        (values, &["default", "rows"][..], named)
    } else {
        let (values, used) = values_of(o, kind)?;
        (values, used, places(name, &binder, kind))
    };
    let mut form = format!("({head}{values}");
    if label != label_of(&binder) {
        form += &format!(" :label {}", quote(label));
    }
    for (k, v) in o.iter().filter(|x| !["name", "label", "kind", "page"].contains(&x.0.as_str()) && !used.contains(&x.0.as_str())) {
        form += &format!(" :{k} {}", option(k, v, kind, switches)?);
    }
    Some(Written { binder, form: form + ")", named })
}

/// What the body calls the parameters of a control that it knows as `form`.
fn places(name: &str, form: &str, kind: &str) -> Vec<(String, Named)> {
    match parts(kind) {
        [] => vec![(name.into(), Named { form: form.into(), kind: kind.into() })],
        all => all.iter().map(|p| (format!("{name}{p}"), Named { form: format!("(get {form} :{p})"), kind: "float".into() })).collect(),
    }
}

/// Number and controls of the blocks of a sequence.
fn blocks(o: &Row, name: &str, binder: &str) -> Option<(String, Vec<(String, Named)>)> {
    let count = o.get("default")?.as_u64().filter(|n| (1..=100).contains(n))? as usize;
    let (mut inner, mut fields): (Vec<String>, Vec<(String, &str, String)>) = (vec![], vec![]);
    let mut switches = BTreeMap::new();
    for r in o.get("rows")?.as_array().filter(|r| !r.is_empty())? {
        let row = r.as_object()?;
        let (field, kind) = (row.get("name")?.as_str()?, row.get("kind")?.as_str()?);
        if kind == "sequence" || kind == "header" {
            return None;
        }
        let c = control(row, true, &|n| fields.iter().any(|f| f.2 == n), &switches)?;
        if matches!(kind, "toggle" | "momentary") {
            switches.insert(field.into(), c.binder.clone());
        }
        inner.push(format!("{} {}", c.binder, c.form));
        fields.push((field.into(), kind, c.binder));
    }
    let named = (0..count).flat_map(|i| {
        fields.iter().flat_map(move |(field, kind, b)| places(&in_block(name, i, field), &format!("(get (at {binder} {i}) :{b})"), kind))
    });
    Some((format!(" {count} [{}]", inner.join(" ")), named.collect()))
}

/// A free name for the body that gives the parameter this name: from the label if that is possible.
fn binder_of(name: &str, label: &str, in_block: bool, taken: &dyn Fn(&str) -> bool) -> Option<String> {
    let word = |n: &str| n.starts_with(|c: char| c.is_ascii_alphabetic()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    // Fields of a block are small letters only.
    let called = |n: &str| host_name(n).map(|h| if in_block { h.to_lowercase() } else { h });
    let fits = |n: &str| word(n) && called(n).as_deref() == Some(name);
    let nice = label.to_lowercase().replace(' ', "-");
    let mut binder = if fits(&nice) { nice } else { name.to_lowercase() };
    while taken(&binder) {
        binder.push('-');
    }
    fits(&binder).then_some(binder)
}

fn float(v: &Value) -> Option<String> {
    let x = v.as_f64()?;
    let f = Lit::F32(x as f32);
    (f.finite() && f.json().as_f64() == Some(x)).then(|| format!("{x:?}"))
}

/// The values of a control as they stand after its head, and the fields that they come from.
fn values_of(o: &Row, kind: &str) -> Option<(String, &'static [&'static str])> {
    let start = o.get("default");
    Some(match kind {
        "int" | "float" => {
            let number = |k: &&str| {
                let v = o.get(*k)?;
                if kind == "int" { v.as_i64().map(|i| i.to_string()) } else { float(v) }
            };
            let all = ["default", "min", "max"].iter().map(number).collect::<Option<Vec<_>>>()?;
            (format!(" {}", all.join(" ")), &["default", "min", "max"])
        }
        "toggle" => (format!(" {}", start?.as_bool()?), &["default"]),
        "pulse" | "momentary" => (String::new(), &[]),
        "choice" | "combo" => {
            let all = o.get("choices")?.as_array()?.iter().map(|c| c.as_str().map(quote)).collect::<Option<Vec<_>>>()?;
            (format!(" {} [{}]", quote(start?.as_str()?), all.join(" ")), &["default", "choices"])
        }
        _ if !parts(kind).is_empty() => {
            let all = start?.as_array().filter(|a| a.len() == parts(kind).len())?;
            (format!(" {}", all.iter().map(float).collect::<Option<Vec<_>>>()?.join(" ")), &["default"])
        }
        _ => {
            let of = if kind == "pick" { format!(" {}", o.get("of")?.as_str()?) } else { String::new() };
            let text = start?.as_str()?;
            let text = if text.is_empty() { String::new() } else { format!(" {}", quote(text)) };
            (of + &text, if kind == "pick" { &["default", "of"] } else { &["default"] })
        }
    })
}

fn option(k: &str, v: &Value, kind: &str, switches: &BTreeMap<String, String>) -> Option<String> {
    let several = !parts(kind).is_empty();
    Some(match (k, v) {
        ("help", Value::String(t)) => quote(t),
        ("line" | "locked", Value::Bool(b)) => b.to_string(),
        ("labels", Value::Array(l)) if matches!(kind, "choice" | "combo") => {
            format!("[{}]", l.iter().map(|t| t.as_str().map(quote)).collect::<Option<Vec<_>>>()?.join(" "))
        }
        ("clamp", Value::Bool(b)) if kind == "float" || several => b.to_string(),
        ("min" | "max", v) if several => format!("{:?}", v.as_f64()?),
        ("enable", Value::String(n)) => switches.get(n)?.clone(),
        _ => return None,
    })
}
