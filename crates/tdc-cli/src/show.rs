//! `tdl schema show`: what one needs to write a few operators, short enough to read whole.
use tdc_schema::resolve::any_of;
use tdc_schema::schema::{ParKind, Param, Params, Target, nearest};

/// Page that nearly every operator has. Its parameters are only named.
const SHARED: &str = "Common";
/// Longer menus, such as lists of fonts, are cut.
const ITEMS: usize = 60;

fn kind(t: &Target, class: &str, name: &str, p: &Param) -> String {
    let items = |open: &str| match &p.menu {
        None => format!("{open}, items not known"),
        Some(m) => {
            let more = m.values.len().saturating_sub(ITEMS);
            let rest = if more == 0 { String::new() } else { format!(" ... {more} more: tdl schema inspect {class} {name}") };
            format!("{open}  {}{rest}", m.values.iter().take(ITEMS).cloned().collect::<Vec<_>>().join(" "))
        }
    };
    match t.kind(class, name) {
        ParKind::Float => "float".into(),
        ParKind::Int => "int".into(),
        ParKind::Bool => "true/false".into(),
        ParKind::Str => "text".into(),
        ParKind::Menu => items("menu"),
        ParKind::OpenMenu if p.menu.is_none() => "text".into(),
        ParKind::OpenMenu => items("text or"),
        ParKind::Pulse => "pulse".into(),
        ParKind::Ref(w) if t.several(class, name) => format!("(ref {}), several as [...], or a pattern", any_of(&w)),
        ParKind::Ref(w) => format!("(ref {})", any_of(&w)),
        ParKind::Unknown => format!("not known ({})", p.ty),
    }
}

fn block(t: &Target, class: &str, all: bool) -> Option<String> {
    let k = t.catalog.classes.get(class)?;
    let wires = t.takes(class).map(|(least, most, _)| match (least, most) {
        (_, 0) => "no inputs".to_string(),
        (a, b) if a == b => format!("{a} input{}", if a == 1 { "" } else { "s" }),
        (a, b) if b > 999 => format!("{a} or more inputs"),
        (a, b) => format!("{a} to {b} inputs"),
    });
    let mut out = format!("{class}{}\n", wires.map_or(String::new(), |w| format!("  {w}")));
    if let Some(x) = t.tox(class) {
        let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(" ") };
        out = format!("{class}  a {} from {}  inputs: {}  outputs: {}\n", x.class, x.path, list(&x.inputs), list(&x.outputs));
    }
    // Neighbours of one group with the same kind share a line.
    let mut rows: Vec<(Vec<&str>, Option<&String>, String)> = vec![];
    let mut shared = vec![];
    for (n, p) in &k.params {
        if p.page == SHARED && !all {
            shared.push(n.as_str());
            continue;
        }
        let mut text =
            if p.ty == Params::SEQUENCE { format!("numbered: {n}0..., {n}1..., as many as needed") } else { kind(t, class, n, p) };
        if let Some(u) = p.group.as_ref().map(|g| format!("{g}unit")).filter(|u| k.params.contains_key(u)) {
            text += &format!("  unit: {u}");
        }
        if let Some(r) = p.range.as_ref().and_then(|r| r.value.as_array()).filter(|r| r.len() == 2) {
            let end = |i: usize| if r[i].is_null() { String::new() } else { r[i].to_string() };
            text += &format!("  {}..{}", end(0), end(1));
        }
        match rows.last_mut() {
            Some((names, g, same)) if g.is_some() && *g == p.group.as_ref() && *same == text => names.push(n),
            _ => rows.push((vec![n], p.group.as_ref(), text)),
        }
    }
    for (names, _, text) in rows {
        out += &format!("  {:<18} {text}\n", names.join(" "));
    }
    if !shared.is_empty() {
        out += &format!("  + common (described with --all): {}\n", shared.join(" "));
    }
    Some(out)
}

/// Text for all names, and whether every one of them is known.
pub fn show(t: &Target, classes: &[String], all: bool) -> (String, bool) {
    let mut good = true;
    let one = |c: &String| {
        block(t, c, all).unwrap_or_else(|| {
            good = false;
            let near = nearest(c, t.catalog.classes.keys().map(String::as_str));
            format!("{c}  is not in the catalog{}\n", near.map_or(String::new(), |n| format!("; did you mean {n}?")))
        })
    };
    let text = classes.iter().map(one).collect::<Vec<_>>().join("\n");
    (text, good)
}
